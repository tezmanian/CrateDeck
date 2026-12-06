//! Real HID access with `hidapi`: discovery and one thread per device.
//!
//! The thread reads with a time limit (so it notices when it is told to
//! stop and when the device is gone) and writes what is queued by the
//! script thread. Reports a script asks for on request (`getFeatureReport`)
//! are read directly under the device lock; the reader holds the lock only
//! while it waits at most [`READ_TIMEOUT_MS`].

use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};

use crate::model::DeviceInfo;

/// How long one read waits (milliseconds).
pub const READ_TIMEOUT_MS: i32 = 8;

/// Largest report that is read (bytes, report id included).
pub const MAX_REPORT: usize = 1024;

/// Which kind of report to write or read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Output report.
    Output,
    /// Feature report.
    Feature,
    /// Input report read on request.
    Input,
}

enum Out {
    Output(Vec<u8>),
    Feature(Vec<u8>),
}

/// All HID interfaces on the system.
pub fn enumerate() -> Result<Vec<DeviceInfo>, String> {
    let api = hidapi::HidApi::new().map_err(|e| e.to_string())?;
    Ok(api
        .device_list()
        .map(|d| DeviceInfo {
            vendor_id: d.vendor_id(),
            product_id: d.product_id(),
            usage_page: d.usage_page(),
            usage: d.usage(),
            interface_number: d.interface_number(),
            path: d.path().to_string_lossy().to_string(),
            name: d.product_string().unwrap_or("").to_string(),
        })
        .collect())
}

/// An open device with its reader/writer thread.
pub struct Link {
    out: Sender<Out>,
    dev: Arc<Mutex<hidapi::HidDevice>>,
    alive: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Output reports dropped because the queue was full.
    pub dropped: Arc<std::sync::atomic::AtomicU64>,
}

impl Link {
    /// Open the device and start its thread. Every input report is passed to
    /// `on_report` (on the device thread – it must not block).
    pub fn open(
        info: &DeviceInfo,
        on_report: impl Fn(Vec<u8>) + Send + 'static,
    ) -> Result<Link, String> {
        let api = hidapi::HidApi::new().map_err(|e| e.to_string())?;
        let path = CString::new(info.path.clone()).map_err(|e| e.to_string())?;
        let dev = api.open_path(&path).map_err(|e| e.to_string())?;
        let dev = Arc::new(Mutex::new(dev));
        let (tx, rx): (Sender<Out>, Receiver<Out>) = bounded(1024);
        let alive = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let dropped = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (d2, a2, s2) = (dev.clone(), alive.clone(), stop.clone());
        let name = info.name.clone();
        let join = std::thread::Builder::new()
            .name("cratedeck-hid".into())
            .spawn(move || run(d2, rx, a2, s2, on_report, &name))
            .map_err(|e| e.to_string())?;
        Ok(Link {
            out: tx,
            dev,
            alive,
            stop,
            join: Mutex::new(Some(join)),
            dropped,
        })
    }

    /// Still connected? (Becomes `false` when the device is unplugged.)
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Queue a report for the device (`id` 0 = unnumbered). Never blocks.
    pub fn send(&self, kind: Kind, id: u8, data: &[u8]) {
        let mut buf = Vec::with_capacity(data.len() + 1);
        buf.push(id);
        buf.extend_from_slice(data);
        let item = match kind {
            Kind::Feature => Out::Feature(buf),
            _ => Out::Output(buf),
        };
        if let Err(TrySendError::Full(_)) = self.out.try_send(item) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Read a report on request (without the id byte); empty on failure.
    pub fn get(&self, kind: Kind, id: u8) -> Vec<u8> {
        let mut buf = vec![0u8; MAX_REPORT];
        buf[0] = id;
        let Ok(dev) = self.dev.lock() else {
            return Vec::new();
        };
        // hidapi has no "get input report" call in this version: input
        // reports a script asks for on request come back empty (the scripts
        // that do this only use it for calibration data).
        let n = match kind {
            Kind::Feature => dev.get_feature_report(&mut buf),
            _ => return Vec::new(),
        };
        match n {
            Ok(n) if n > 1 => buf[1..n].to_vec(),
            _ => Vec::new(),
        }
    }

    /// Stop the thread and wait for it (the device closes with the last
    /// reference).
    pub fn close(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let j = self.join.lock().ok().and_then(|mut g| g.take());
        if let Some(j) = j {
            let _ = j.join();
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn run(
    dev: Arc<Mutex<hidapi::HidDevice>>,
    rx: Receiver<Out>,
    alive: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    on_report: impl Fn(Vec<u8>),
    name: &str,
) {
    let mut buf = vec![0u8; MAX_REPORT];
    let mut write_errors = 0u32;
    while !stop.load(Ordering::Relaxed) {
        {
            let Ok(d) = dev.lock() else { break };
            match d.read_timeout(&mut buf, READ_TIMEOUT_MS) {
                Ok(0) => {}
                Ok(n) => on_report(buf[..n].to_vec()),
                Err(e) => {
                    tracing::warn!("HID {name}: Lesen fehlgeschlagen ({e}) – getrennt?");
                    alive.store(false, Ordering::Relaxed);
                    break;
                }
            }
        }
        // Give a waiting `get` its turn, then write what is queued.
        std::thread::sleep(Duration::from_micros(200));
        while let Ok(o) = rx.try_recv() {
            let Ok(d) = dev.lock() else { return };
            let r = match &o {
                Out::Output(b) => d.write(b).map(|_| ()),
                Out::Feature(b) => d.send_feature_report(b),
            };
            match r {
                Ok(()) => write_errors = 0,
                Err(e) => {
                    write_errors += 1;
                    if write_errors >= 20 {
                        tracing::warn!("HID {name}: Schreiben fehlgeschlagen ({e}) – getrennt?");
                        alive.store(false, Ordering::Relaxed);
                        return;
                    }
                }
            }
        }
    }
    alive.store(false, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    #[test]
    fn looking_for_devices_never_panics() {
        // Without any HID device (CI machines) the list is simply empty.
        let _ = super::enumerate();
    }
}
