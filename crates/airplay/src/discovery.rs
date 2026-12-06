//! Finding speakers: DNS-SD browse for `_raop._tcp` in the background.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceEvent};

use crate::txt::DeviceInfo;

/// The service type of AirPlay audio receivers.
pub const SERVICE: &str = "_raop._tcp.local.";

/// Keys of the TXT record we read.
const KEYS: [&str; 7] = ["cn", "et", "pw", "am", "sr", "ch", "sm"];

/// Browses the network until dropped.
pub struct Discovery {
    daemon: ServiceDaemon,
    devices: Arc<Mutex<Vec<DeviceInfo>>>,
    thread: Option<JoinHandle<()>>,
}

impl Discovery {
    /// Start browsing.
    pub fn start() -> Result<Self, String> {
        let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
        let rx = daemon.browse(SERVICE).map_err(|e| e.to_string())?;
        let devices: Arc<Mutex<Vec<DeviceInfo>>> = Arc::default();
        let list = devices.clone();
        let thread = std::thread::Builder::new()
            .name("cratedeck-airplay-mdns".into())
            .spawn(move || loop {
                match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(ServiceEvent::ServiceResolved(info)) => {
                        let Some(addr) = info.get_addresses_v4().into_iter().next().copied() else {
                            continue;
                        };
                        let txt = KEYS
                            .iter()
                            .filter_map(|k| {
                                info.get_property_val_str(k)
                                    .map(|v| (k.to_string(), v.to_string()))
                            })
                            .collect();
                        let mut d =
                            DeviceInfo::from_txt(info.get_fullname(), addr, info.get_port(), &txt);
                        // Everything the device announced, for the network monitor.
                        let mut all: Vec<(String, String)> = info
                            .get_properties()
                            .iter()
                            .map(|p| (p.key().to_string(), p.val_str().to_string()))
                            .collect();
                        all.sort();
                        d.raw_txt = all;
                        if let Ok(mut l) = list.lock() {
                            l.retain(|x| x.id != d.id);
                            l.push(d);
                        }
                    }
                    Ok(ServiceEvent::ServiceRemoved(_, fullname)) => {
                        let (id, _) = crate::txt::split_instance(&fullname);
                        if let Ok(mut l) = list.lock() {
                            l.retain(|x| x.id != id);
                        }
                    }
                    Ok(_) => {}
                    Err(e) if e.to_string().contains("timed out") => {}
                    Err(_) => return,
                }
            })
            .ok();
        Ok(Self {
            daemon,
            devices,
            thread,
        })
    }

    /// The speakers found so far (sorted by name).
    pub fn devices(&self) -> Vec<DeviceInfo> {
        let mut v = self.devices.lock().map(|l| l.clone()).unwrap_or_default();
        v.sort_by_key(|a| a.name.to_lowercase());
        v
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
