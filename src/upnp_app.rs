//! UPnP / DLNA / Sonos speakers in the app: finding them, the stream of the
//! master (encoded once to MP3 and served over HTTP), one session thread per
//! chosen speaker that tells it to play and keeps it playing, volume,
//! titles. Nothing here runs in the audio callback; the master reaches us
//! through the same tap as recording, broadcast and AirPlay (always the real
//! master, also in the sandbox).

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_audio::tap::Subscription;
use upnp_out::discovery::{Config as SearchConfig, Discovery};
use upnp_out::renderer::{self, Transport};
use upnp_out::sonos::Group;
use upnp_out::{Device, Hub, StreamServer};

use crate::app::CrateDeckApp;
use crate::broadcast::encode::{Convert, Mp3Stream, StreamEncoder};
use crate::broadcast::leading::LeadTracker;
use crate::i18n::tr;

/// State of one speaker for the list.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// Telling it to play.
    Connecting,
    /// It plays our stream.
    Playing,
    /// Lost or refused; trying again (the reason).
    Retrying(String),
}

/// Text of a status.
pub fn status_text(s: &Status) -> String {
    match s {
        Status::Connecting => tr("verbindet …").into(),
        Status::Playing => tr("spielt").into(),
        Status::Retrying(why) => tf!(
            "Fehler: {why} – neuer Versuch",
            "Error: {why} – trying again"
        ),
    }
}

/// The encoder thread and the servers.
struct Stream {
    hub: Arc<Hub>,
    servers: HashMap<Ipv4Addr, StreamServer>,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

struct Session {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
    url: String,
    volumes: Vec<(String, Arc<AtomicU8>)>,
}

impl Session {
    fn end(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// State of the UPnP output (GUI side).
#[derive(Default)]
pub struct UpnpState {
    discovery: Option<Discovery>,
    /// Devices found (refreshed about once a second).
    pub devices: Vec<Device>,
    /// Sonos zone groups (refreshed every few seconds).
    pub groups: Vec<Group>,
    groups_slot: Arc<Mutex<Option<Vec<Group>>>>,
    groups_busy: Arc<AtomicBool>,
    groups_at: Option<Instant>,
    checked: Option<Instant>,
    stream: Option<Stream>,
    sessions: HashMap<String, Session>,
    /// Status per speaker (UPnP id of the coordinator).
    pub status: Arc<Mutex<HashMap<String, Status>>>,
    lead: LeadTracker,
    automix_deck: Option<usize>,
    sent_title: String,
    started: Option<Instant>,
    /// The stream server could not start (the reason).
    pub error: Option<String>,
}

impl UpnpState {
    /// Search again right now.
    pub fn rescan(&self) {
        if let Some(d) = &self.discovery {
            d.rescan();
        }
    }

    /// Speakers that are being played to right now.
    pub fn playing(&self) -> usize {
        self.status
            .lock()
            .map(|s| s.values().filter(|v| **v == Status::Playing).count())
            .unwrap_or(0)
    }

    /// Is the output running (speakers chosen and found)?
    pub fn active(&self) -> bool {
        !self.sessions.is_empty()
    }
}

/// Encode the master tap to MP3 (320 kbit/s, 44.1 kHz) and push it to the
/// hub: once for all speakers.
fn encoder(sub: Subscription, hub: Arc<Hub>, stop: Arc<AtomicBool>) {
    let Ok(mut enc) = Mp3Stream::new(320, 44_100) else {
        tracing::warn!("UPnP: MP3-Kodierer nicht verfügbar");
        return;
    };
    let mut conv: Option<(u32, Convert)> = None;
    let (mut pcm, mut out) = (Vec::new(), Vec::new());
    while !stop.load(Ordering::Relaxed) {
        let Some(b) = sub.recv(Duration::from_millis(100)) else {
            continue;
        };
        if conv.as_ref().map(|c| c.0) != Some(b.rate) {
            match Convert::new(b.rate, 44_100) {
                Ok(c) => conv = Some((b.rate, c)),
                Err(e) => {
                    tracing::warn!("UPnP: Abtastratenwandlung: {e}");
                    return;
                }
            }
        }
        pcm.clear();
        out.clear();
        let Some((_, c)) = conv.as_mut() else {
            continue;
        };
        if c.push(&b.samples, &mut pcm).is_err() || enc.encode(&pcm, &mut out).is_err() {
            continue;
        }
        hub.push(&out);
    }
}

/// One speaker's session: tell it to play, watch it, start again when it
/// stops (a dropped connection), apply volumes.
fn session(
    dev: Device,
    rooms: Vec<(Device, Arc<AtomicU8>)>,
    url: String,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<HashMap<String, Status>>>,
) {
    let key = dev.udn.clone();
    let set = |s: Status| {
        if let Ok(mut m) = status.lock() {
            m.insert(key.clone(), s);
        }
    };
    let sleep = |ms: u64| {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let mut last_vol: HashMap<String, u8> = HashMap::new();
    let mut need_start = true;
    let mut started = Instant::now();
    let mut errors = 0;
    set(Status::Connecting);
    while !stop.load(Ordering::Relaxed) {
        if need_start {
            match renderer::play_stream(&dev, &url, "CrateDeck") {
                Ok(()) => {
                    need_start = false;
                    started = Instant::now();
                    errors = 0;
                }
                Err(e) => {
                    set(Status::Retrying(e.to_string()));
                    sleep(5000);
                    continue;
                }
            }
        }
        // Volumes first (the speaker may start loud otherwise).
        for (d, v) in &rooms {
            let want = v.load(Ordering::Relaxed);
            if last_vol.get(&d.udn) != Some(&want) && renderer::set_volume(d, want).is_ok() {
                last_vol.insert(d.udn.clone(), want);
            }
        }
        match renderer::transport(&dev) {
            Ok(Transport::Playing) => {
                errors = 0;
                set(Status::Playing);
            }
            Ok(Transport::Transitioning) => set(Status::Connecting),
            Ok(_) => {
                // Stopped by itself (the connection dropped): Play again; if
                // that is refused, start from the beginning.
                if started.elapsed() > Duration::from_secs(4) {
                    set(Status::Retrying(tr("gestoppt").to_string()));
                    if renderer::play(&dev).is_err() {
                        need_start = true;
                    }
                    started = Instant::now();
                }
            }
            Err(e) => {
                errors += 1;
                set(Status::Retrying(e.to_string()));
                if errors >= 3 {
                    need_start = true;
                }
            }
        }
        sleep(1500);
    }
    // Leaving: stop the speaker (best effort) and forget its state.
    let _ = renderer::stop(&dev);
    if let Ok(mut m) = status.lock() {
        m.remove(&key);
    }
}

fn percent(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 100.0).round() as u8
}

impl CrateDeckApp {
    /// Settings changed: apply at the next opportunity.
    pub fn upnp_refresh(&mut self) {
        self.upnp.checked = None;
    }

    /// Per frame: refresh the list, start/stop stream and sessions, titles.
    pub fn upnp_tick(&mut self) {
        if self.demo_mode {
            return;
        }
        let wanted = !self.cfg.upnp.selected.is_empty();
        if (wanted || self.settings.open) && self.upnp.discovery.is_none() {
            self.upnp.discovery = Some(Discovery::start(SearchConfig::default()));
        }
        if let Some(g) = self.upnp.groups_slot.lock().ok().and_then(|mut s| s.take()) {
            self.upnp.groups = g;
        }
        let due = self
            .upnp
            .checked
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(800));
        if due {
            self.upnp.checked = Some(Instant::now());
            if let Some(d) = &self.upnp.discovery {
                self.upnp.devices = d.devices();
            }
            self.upnp_groups_refresh();
            self.upnp_sync();
        }
        self.upnp_title();
        // Only the network: the sound card plays just the headphones.
        if self.cfg.airplay.mode == crate::airplay_app::Mode::Only && self.upnp.active() {
            self.engine.shared.mixer.master_mute.set(true);
        }
    }

    /// Ask a Sonos player for the zone groups (in a thread; it is a network
    /// call).
    fn upnp_groups_refresh(&mut self) {
        let due = self
            .upnp
            .groups_at
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(10));
        if !due || self.upnp.groups_busy.load(Ordering::Relaxed) {
            return;
        }
        let sonos: Vec<Device> = self
            .upnp
            .devices
            .iter()
            .filter(|d| d.kind == upnp_out::Kind::Sonos && d.zone_topology.is_some())
            .cloned()
            .collect();
        if sonos.is_empty() {
            return;
        }
        self.upnp.groups_at = Some(Instant::now());
        self.upnp.groups_busy.store(true, Ordering::Relaxed);
        let (slot, busy) = (self.upnp.groups_slot.clone(), self.upnp.groups_busy.clone());
        std::thread::spawn(move || {
            // Any player knows the groups of all.
            for d in &sonos {
                if let Ok(g) = renderer::zone_groups(d) {
                    if let Ok(mut s) = slot.lock() {
                        *s = Some(g);
                    }
                    break;
                }
            }
            busy.store(false, Ordering::Relaxed);
        });
    }

    /// The speakers to play to: chosen and found, with their rooms.
    fn upnp_targets(&self) -> Vec<(Device, Vec<Device>)> {
        self.cfg
            .upnp
            .selected
            .iter()
            .filter_map(|udn| {
                let dev = self
                    .upnp
                    .devices
                    .iter()
                    .find(|d| &d.udn == udn && d.usable())?;
                let members: Vec<Device> = self
                    .upnp
                    .groups
                    .iter()
                    .find(|g| g.coordinator == dev.uuid())
                    .map(|g| {
                        g.members
                            .iter()
                            .filter_map(|m| {
                                self.upnp
                                    .devices
                                    .iter()
                                    .find(|d| d.uuid() == m.uuid)
                                    .cloned()
                            })
                            .collect()
                    })
                    .filter(|v: &Vec<Device>| !v.is_empty())
                    .unwrap_or_else(|| vec![dev.clone()]);
                Some((dev.clone(), members))
            })
            .collect()
    }

    /// Start, update or stop stream and sessions to match the settings.
    fn upnp_sync(&mut self) {
        let targets = self.upnp_targets();
        if targets.is_empty() {
            for (_, s) in self.upnp.sessions.drain() {
                s.end();
            }
            self.upnp.stream = None;
            if let Ok(mut m) = self.upnp.status.lock() {
                m.clear();
            }
            if self.airplay.output.is_none() {
                // Nothing on the network any more: the sound card plays the
                // master again.
                self.engine.shared.mixer.master_mute.set(false);
            }
            return;
        }
        if self.upnp.stream.is_none() {
            let hub = Hub::new();
            let stop = Arc::new(AtomicBool::new(false));
            let sub = self.engine.tap().subscribe(48_000 * 3);
            let (h2, s2) = (hub.clone(), stop.clone());
            let join = std::thread::Builder::new()
                .name("cratedeck-upnp-encoder".into())
                .spawn(move || encoder(sub, h2, s2))
                .ok();
            self.upnp.stream = Some(Stream {
                hub,
                servers: HashMap::new(),
                stop,
                join,
            });
            self.upnp.started = Some(Instant::now());
            self.upnp.lead = LeadTracker::default();
            self.upnp.sent_title.clear();
        }
        // One server per interface the speakers are reached on (never on
        // all interfaces).
        let mut urls: HashMap<String, String> = HashMap::new();
        let mut error = None;
        if let Some(st) = self.upnp.stream.as_mut() {
            let vias: Vec<Ipv4Addr> = targets
                .iter()
                .filter_map(|(d, _)| d.via.or_else(|| upnp_out::ssdp::local_address_for(d.host)))
                .collect();
            st.servers.retain(|ip, _| vias.contains(ip));
            for ip in &vias {
                if !st.servers.contains_key(ip) {
                    match StreamServer::start(*ip, 0, st.hub.clone()) {
                        Ok(s) => {
                            st.servers.insert(*ip, s);
                        }
                        Err(e) => error = Some(e.to_string()),
                    }
                }
            }
            for (d, _) in &targets {
                if let Some(via) = d.via.or_else(|| upnp_out::ssdp::local_address_for(d.host)) {
                    if let Some(s) = st.servers.get(&via) {
                        urls.insert(d.udn.clone(), s.url(via));
                    }
                }
            }
        }
        self.upnp.error = error;
        // Sessions that are no longer wanted or whose URL changed.
        let keep: Vec<String> = targets.iter().map(|(d, _)| d.udn.clone()).collect();
        let stale: Vec<String> = self
            .upnp
            .sessions
            .iter()
            .filter(|(k, s)| !keep.contains(k) || urls.get(*k) != Some(&s.url))
            .map(|(k, _)| k.clone())
            .collect();
        for k in stale {
            if let Some(s) = self.upnp.sessions.remove(&k) {
                s.end();
            }
        }
        for (dev, members) in targets {
            let Some(url) = urls.get(&dev.udn).cloned() else {
                continue;
            };
            // Volumes: per room, from the settings (running sessions follow).
            let vols: Vec<(String, f32)> = members
                .iter()
                .map(|m| {
                    (
                        m.udn.clone(),
                        self.cfg.upnp.volumes.get(&m.udn).copied().unwrap_or(0.3),
                    )
                })
                .collect();
            if let Some(s) = self.upnp.sessions.get(&dev.udn) {
                for ((udn, v), (k, atom)) in vols.iter().zip(s.volumes.iter()) {
                    if udn == k {
                        atom.store(percent(*v), Ordering::Relaxed);
                    }
                }
                continue;
            }
            let atoms: Vec<(String, Arc<AtomicU8>)> = vols
                .iter()
                .map(|(u, v)| (u.clone(), Arc::new(AtomicU8::new(percent(*v)))))
                .collect();
            let rooms: Vec<(Device, Arc<AtomicU8>)> = members
                .iter()
                .zip(atoms.iter())
                .map(|(m, (_, a))| (m.clone(), a.clone()))
                .collect();
            let stop = Arc::new(AtomicBool::new(false));
            let (d2, s2, st2, u2) = (
                dev.clone(),
                stop.clone(),
                self.upnp.status.clone(),
                url.clone(),
            );
            let join = std::thread::Builder::new()
                .name("cratedeck-upnp-session".into())
                .spawn(move || session(d2, rooms, u2, s2, st2))
                .ok();
            self.upnp.sessions.insert(
                dev.udn.clone(),
                Session {
                    stop,
                    join,
                    url,
                    volumes: atoms,
                },
            );
        }
        // Speakers that dropped out or came back: tell the user.
        let _ = &self.upnp.status;
    }

    /// The title heard on the master goes into the stream's ICY metadata
    /// (the Sonos app shows it).
    fn upnp_title(&mut self) {
        if self.upnp.stream.is_none() {
            return;
        }
        let secs = self
            .upnp
            .started
            .map(|s| s.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        let mut lead = std::mem::take(&mut self.upnp.lead);
        let mut am = self.upnp.automix_deck;
        let changed = self.lead_update(&mut lead, &mut am, secs);
        self.upnp.lead = lead;
        self.upnp.automix_deck = am;
        if changed.is_none() {
            return;
        }
        let Some(track) = self.upnp.lead.current() else {
            return;
        };
        let t = (0..core_audio::NUM_DECKS)
            .filter_map(|d| self.master_loaded(d))
            .find(|l| l.id == track)
            .map(|l| (l.title.clone(), l.artist.clone()));
        if let (Some((title, artist)), Some(st)) = (t, &self.upnp.stream) {
            let text = if artist.is_empty() {
                title
            } else {
                format!("{artist} – {title}")
            };
            if text != self.upnp.sent_title {
                st.hub.set_title(&text);
                self.upnp.sent_title = text;
            }
        }
    }

    /// The text for the top bar: all network outputs together.
    pub fn network_summary(&self) -> Option<String> {
        let ap = self.airplay.output.as_ref().map(|o| {
            let n = o
                .status()
                .iter()
                .filter(|s| s.state == airplay::DeviceState::Playing)
                .count();
            (n, o.delay_secs())
        });
        let up = self.upnp.playing();
        let (mut n, mut delay) = (0usize, 0.0f64);
        if let Some((a, d)) = ap {
            n += a;
            if a > 0 {
                delay = delay.max(d);
            }
        }
        if up > 0 {
            n += up;
            delay = delay.max(f64::from(self.cfg.upnp.display_delay_secs));
        }
        if self.airplay.output.is_none() && !self.upnp.active() {
            return None;
        }
        Some(if n == 0 {
            tr("Netzwerk: verbindet …").to_string()
        } else {
            tf!(
                "Netzwerk: {n} Lautsprecher · ca. {delay:.0} s Verzögerung",
                "Network: {n} speaker(s) · about {delay:.0} s delay"
            )
        })
    }

    /// Network speakers for MCP: the common list with state.
    pub fn network_list(&self) -> Vec<serde_json::Value> {
        let forced = &self.cfg.airplay.force_airplay1;
        let rows = crate::netspeakers::merge(
            &self.airplay.devices,
            &self.upnp.devices,
            &self.upnp.groups,
            forced,
        );
        let ap_status = self
            .airplay
            .output
            .as_ref()
            .map(|o| o.status())
            .unwrap_or_default();
        let up_status = self
            .upnp
            .status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default();
        rows.iter()
            .map(|r| {
                use crate::netspeakers::Route;
                let (selected, state, volume) = match r.route {
                    Route::AirPlay => (
                        self.cfg.airplay.selected.contains(&r.key),
                        ap_status
                            .iter()
                            .find(|s| s.id == r.key)
                            .map(|s| crate::airplay_app::state_text(&s.state)),
                        self.cfg.airplay.volumes.get(&r.key).copied(),
                    ),
                    _ => (
                        self.cfg.upnp.selected.contains(&r.key),
                        up_status.get(&r.key).map(status_text),
                        self.cfg.upnp.volumes.get(&r.key).copied(),
                    ),
                };
                serde_json::json!({
                    "id": r.key,
                    "name": r.name,
                    "route": r.route.label(),
                    "model": r.model,
                    "address": r.host.to_string(),
                    "rooms": r.rooms.iter().map(|x| x.name.clone()).collect::<Vec<_>>(),
                    "supported": r.unsupported.is_none(),
                    "unsupported_reason": r.unsupported,
                    "selected": selected,
                    "volume": volume,
                    "state": state,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use upnp_out::server::{IcyReader, ICY_METAINT};

    /// The real encoder (LAME, 320 kbit/s, 44.1 kHz) behind the stream
    /// server: a client gets valid MP3 frames and the title.
    #[test]
    fn the_encoded_master_reaches_a_client_as_valid_mp3_with_a_title() {
        let hub = Hub::with_queue(4000);
        hub.set_title("Artist – Titel & Co");
        let srv = StreamServer::start(Ipv4Addr::LOCALHOST, 0, hub.clone()).unwrap();
        let url = srv.url(Ipv4Addr::LOCALHOST);
        let path = format!(
            "/{}",
            url.split_once("//").unwrap().1.split_once('/').unwrap().1
        );
        let mut s = TcpStream::connect(srv.addr()).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(format!("GET {path} HTTP/1.0\r\nIcy-MetaData: 1\r\n\r\n").as_bytes())
            .unwrap();
        for _ in 0..500 {
            if hub.clients() == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // 3 s of a tone at the engine's rate, converted and encoded as the
        // encoder thread does it.
        let mut conv = Convert::new(48_000, 44_100).unwrap();
        let mut enc = Mp3Stream::new(320, 44_100).unwrap();
        let tone: Vec<f32> = (0..48_000 * 4)
            .flat_map(|i| {
                let v = 0.3 * (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin();
                [v, v]
            })
            .collect();
        for block in tone.chunks(512 * 2) {
            let (mut pcm, mut out) = (Vec::new(), Vec::new());
            conv.push(block, &mut pcm).unwrap();
            enc.encode(&pcm, &mut out).unwrap();
            hub.push(&out);
        }
        let mut head = Vec::new();
        let mut tmp = [0u8; 8192];
        // Read the head, then the body through the ICY reader.
        let mut reader: Option<IcyReader> = None;
        while reader.as_ref().is_none_or(|r| r.audio.len() < 100_000) {
            let n = s.read(&mut tmp).unwrap();
            assert!(n > 0, "closed early");
            if reader.is_none() {
                head.extend_from_slice(&tmp[..n]);
                if let Some(i) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                    let text = String::from_utf8_lossy(&head[..i]).to_string();
                    assert!(text.contains(&format!("icy-metaint: {ICY_METAINT}")));
                    let mut r = IcyReader::new(ICY_METAINT);
                    r.feed(&head[i + 4..]);
                    reader = Some(r);
                }
            } else if let Some(r) = reader.as_mut() {
                r.feed(&tmp[..n]);
            }
        }
        let r = reader.unwrap();
        let scan = upnp_out::mp3::scan(&r.audio);
        assert!(scan.frames > 100, "{scan:?}");
        assert_eq!(scan.breaks, 0, "the frame chain is unbroken");
        assert_eq!(
            r.titles.first().map(String::as_str),
            Some("Artist – Titel & Co")
        );
    }
}
