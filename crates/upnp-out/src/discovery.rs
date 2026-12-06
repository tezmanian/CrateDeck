//! Finding renderers in the background: `M-SEARCH` every 30 seconds on all
//! interfaces plus the `NOTIFY` messages devices send themselves. The
//! description of each new device is read, and the interface it can be
//! reached on is remembered.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::device::{self, Device};
use crate::ssdp::{self, Kind as MsgKind, Message};

/// How the search is done.
#[derive(Debug, Clone)]
pub struct Config {
    /// Where `M-SEARCH` goes (the SSDP group by default).
    pub targets: Vec<SocketAddr>,
    /// Our addresses to search from (`None` = all interfaces).
    pub interfaces: Option<Vec<Ipv4Addr>>,
    /// Time between two searches.
    pub interval: Duration,
    /// How long one search listens for answers.
    pub listen: Duration,
    /// Also listen for `NOTIFY` messages.
    pub notify: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            targets: vec![SocketAddr::from((ssdp::GROUP, ssdp::PORT))],
            interfaces: None,
            interval: Duration::from_secs(30),
            listen: Duration::from_millis(2500),
            notify: true,
        }
    }
}

struct Entry {
    device: Device,
    seen: Instant,
}

/// Devices not heard from for this long are forgotten.
const EXPIRE: Duration = Duration::from_secs(300);

/// What one pass of the search found, merged with what is known.
fn merge(known: &mut Vec<Entry>, tried: &mut Vec<(String, Instant)>, msgs: &[Message]) {
    for m in msgs {
        if m.kind == MsgKind::ByeBye {
            known.retain(|e| e.device.udn != m.udn());
            continue;
        }
        if let Some(e) = known.iter_mut().find(|e| e.device.location == m.location) {
            e.seen = Instant::now();
            if m.via.is_some() {
                e.device.via = m.via.or(e.device.via);
            }
            continue;
        }
        // A location that failed lately is left alone for a while.
        if tried
            .iter()
            .any(|(l, t)| *l == m.location && t.elapsed() < Duration::from_secs(30))
        {
            continue;
        }
        tried.retain(|(l, _)| *l != m.location);
        match device::fetch(&m.location, Duration::from_secs(3)) {
            Ok(mut d) => {
                // Both search targets of a Sonos answer with the same
                // description: the first one wins.
                if known.iter().any(|e| e.device.udn == d.udn) {
                    continue;
                }
                if m.via.is_some() {
                    d.via = m.via;
                }
                known.push(Entry {
                    device: d,
                    seen: Instant::now(),
                });
            }
            Err(e) => {
                tracing::debug!("UPnP: Beschreibung {} nicht lesbar: {e}", m.location);
                tried.push((m.location.clone(), Instant::now()));
            }
        }
    }
    known.retain(|e| e.seen.elapsed() < EXPIRE);
}

/// One search and read of the descriptions (used by tests and for a first
/// look without the background thread).
pub fn find(cfg: &Config) -> Vec<Device> {
    let from = cfg
        .interfaces
        .clone()
        .unwrap_or_else(ssdp::local_interfaces);
    let msgs = ssdp::search(
        &cfg.targets,
        &from,
        &[ssdp::ST_RENDERER, ssdp::ST_ZONEPLAYER],
        cfg.listen,
    );
    let mut known = Vec::new();
    merge(&mut known, &mut Vec::new(), &msgs);
    known.into_iter().map(|e| e.device).collect()
}

/// The background search.
pub struct Discovery {
    devices: Arc<Mutex<Vec<Device>>>,
    stop: Arc<AtomicBool>,
    rescan: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Discovery {
    /// Start searching (first search at once).
    pub fn start(cfg: Config) -> Self {
        let devices: Arc<Mutex<Vec<Device>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let rescan = Arc::new(AtomicBool::new(true));
        let (d2, s2, r2) = (devices.clone(), stop.clone(), rescan.clone());
        let join = std::thread::Builder::new()
            .name("cratedeck-upnp-search".into())
            .spawn(move || {
                let from = cfg
                    .interfaces
                    .clone()
                    .unwrap_or_else(ssdp::local_interfaces);
                let listener = cfg
                    .notify
                    .then(|| ssdp::NotifyListener::open(&from))
                    .flatten();
                let mut known: Vec<Entry> = Vec::new();
                let mut tried = Vec::new();
                let mut last = Instant::now() - cfg.interval;
                while !s2.load(Ordering::Relaxed) {
                    let mut msgs = Vec::new();
                    if r2.swap(false, Ordering::Relaxed) || last.elapsed() >= cfg.interval {
                        last = Instant::now();
                        // Interfaces can come and go: look again each time.
                        let from = cfg
                            .interfaces
                            .clone()
                            .unwrap_or_else(ssdp::local_interfaces);
                        msgs.extend(ssdp::search(
                            &cfg.targets,
                            &from,
                            &[ssdp::ST_RENDERER, ssdp::ST_ZONEPLAYER],
                            cfg.listen,
                        ));
                    }
                    match &listener {
                        Some(l) => {
                            if let Some(m) = l.poll() {
                                msgs.push(m);
                            }
                        }
                        None => {
                            if msgs.is_empty() {
                                std::thread::sleep(Duration::from_millis(100));
                            }
                        }
                    }
                    if !msgs.is_empty() {
                        merge(&mut known, &mut tried, &msgs);
                        if let Ok(mut d) = d2.lock() {
                            *d = known.iter().map(|e| e.device.clone()).collect();
                        }
                    }
                }
            })
            .ok();
        Self {
            devices,
            stop,
            rescan,
            join,
        }
    }

    /// The devices known now.
    pub fn devices(&self) -> Vec<Device> {
        self.devices.lock().map(|d| d.clone()).unwrap_or_default()
    }

    /// Search again right now.
    pub fn rescan(&self) {
        self.rescan.store(true, Ordering::Relaxed);
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
