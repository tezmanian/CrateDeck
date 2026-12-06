//! HID controllers in the app: finding devices, running the Mixxx HID
//! mappings, recordings of input reports.
//!
//! A manager thread looks for devices every 2 seconds (like MIDI). For a
//! device that a mapping recognises (vendor, product, usage page, usage,
//! interface from the `*.hid.xml`, or a mapping chosen by hand) it opens the
//! device (`hid-ctl`: one reader/writer thread) and starts the mapping's
//! script thread (`mixxx-script`): input reports go to `incomingData`, what
//! the script sends goes to the device through a queue. Unplugging and
//! plugging in again need no restart. Nothing here runs in the audio
//! callback.
//!
//! Displays (the screens of some controllers) are not supported: big
//! reports (≥ 256 bytes) are dropped.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use hid_ctl::device::{self, Kind, Link};
use hid_ctl::hints::{self, Access};
use hid_ctl::rec::Recorder;
use hid_ctl::{DeviceInfo, Match};
use mixxx_script::bridge::{self, Msg};
use mixxx_script::HidReport;

use crate::app::MidiUi;
use crate::config;
use crate::control::Ctl;
use crate::mixxx_host::{AppBackend, HidIo};

/// How often the system is looked at.
const SCAN_EVERY: Duration = Duration::from_secs(2);
/// After a failed open the device is left alone for this long.
const RETRY_AFTER: Duration = Duration::from_secs(10);
/// Reports of this size and more are display pictures: dropped.
const DISPLAY_BYTES: usize = 256;

/// A Mixxx HID mapping found on disk.
#[derive(Debug, Clone)]
pub struct HidMapping {
    /// Name from the XML.
    pub name: String,
    /// File name of the `*.hid.xml`.
    pub file: String,
    /// Folder of the XML and its scripts.
    pub dir: PathBuf,
    /// Devices it names.
    pub matches: Vec<Match>,
}

/// Where HID mappings are looked for: `hid/` in the settings folder (put
/// them there by hand) and the downloaded Mixxx releases.
pub fn mapping_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    let user = config::config_dir().join("hid");
    let src = crate::mixxx_update::source_dir();
    for root in [user, src] {
        v.push(root.clone());
        if let Ok(rd) = std::fs::read_dir(&root) {
            for e in rd.flatten() {
                if e.path().is_dir() {
                    v.push(e.path());
                }
            }
        }
    }
    v
}

/// All HID mappings in `dirs` (the first of a file name wins).
pub fn find_mappings(dirs: &[PathBuf]) -> Vec<HidMapping> {
    let mut out: Vec<HidMapping> = Vec::new();
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for e in rd.flatten() {
            let file = e.file_name().to_string_lossy().to_string();
            if !file.ends_with(".hid.xml") || out.iter().any(|m| m.file == file) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let Ok(p) = midi::mixxx::parse_xml(&text) else {
                continue;
            };
            out.push(HidMapping {
                name: p.name.clone(),
                file,
                dir: dir.clone(),
                matches: p
                    .hid
                    .iter()
                    .map(|h| Match {
                        vendor_id: h.vendor_id,
                        product_id: h.product_id,
                        usage_page: h.usage_page,
                        usage: h.usage,
                        interface_number: h.interface_number,
                    })
                    .collect(),
            });
        }
    }
    out.sort_by_key(|m| m.name.to_lowercase());
    out
}

/// Which mapping fits a device: the one chosen by hand for its ids, else the
/// first whose description matches.
pub fn pick_mapping<'a>(
    d: &DeviceInfo,
    mappings: &'a [HidMapping],
    manual: &std::collections::BTreeMap<String, String>,
) -> Option<&'a HidMapping> {
    let ids = ids_of(d);
    if let Some(f) = manual.get(&ids) {
        if let Some(m) = mappings.iter().find(|m| &m.file == f) {
            return Some(m);
        }
    }
    mappings
        .iter()
        .find(|m| m.matches.iter().any(|x| hid_ctl::matches(d, x)))
}

/// `vvvv:pppp` in hex.
pub fn ids_of(d: &DeviceInfo) -> String {
    format!("{:04x}:{:04x}", d.vendor_id, d.product_id)
}

/// State of one device for the settings page.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// The mapping runs.
    Running,
    /// No mapping recognises the device.
    NoMapping,
    /// The system refuses access.
    Denied(Access),
    /// Opening or the script failed.
    Error(String),
    /// Was running; unplugged or stopped.
    Stopped(String),
}

/// One line of the device list.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// System path (identifies the interface).
    pub key: String,
    /// `vvvv:pppp`.
    pub ids: String,
    /// Name the device reports.
    pub name: String,
    /// Mapping in use / chosen.
    pub mapping: Option<String>,
    /// State.
    pub status: Status,
    /// A recording is running.
    pub recording: bool,
    /// Input reports so far (running devices).
    pub reports: u64,
}

/// What the settings page shows.
#[derive(Debug, Clone, Default)]
pub struct HidState {
    /// Devices.
    pub rows: Vec<Row>,
    /// All mappings found: (name, file, chosen by hand = names no device).
    pub mappings: Vec<(String, String, bool)>,
    /// The last recording that was saved.
    pub last_recording: Option<PathBuf>,
    /// The system could not be searched.
    pub scan_error: Option<String>,
}

/// Commands from the settings page.
pub enum Cmd {
    /// Look again now.
    Rescan,
    /// Turn the whole thing on or off.
    Enable(bool),
    /// Mapping by hand: (ids, file name or none).
    Manual(String, Option<String>),
    /// Start or stop recording the reports of a device (by key).
    Record(String, bool),
}

struct Session {
    link: Arc<Link>,
    script: Option<bridge::Handle>,
    mapping: String,
    recorder: Arc<Mutex<Option<Recorder>>>,
    ids: String,
    name: String,
    reports: Arc<std::sync::atomic::AtomicU64>,
}

impl Session {
    fn stop(mut self) {
        if let Some(h) = self.script.take() {
            h.stop();
        }
        self.link.close();
    }

    fn script_error(&self) -> Option<String> {
        self.script
            .as_ref()
            .and_then(|h| h.status().error)
            .filter(|_| self.script.as_ref().is_some_and(|h| !h.status().running))
    }
}

/// The device as a script sees it.
struct LinkIo(Arc<Link>);

impl HidIo for LinkIo {
    fn send(&self, kind: HidReport, id: u8, data: &[u8]) {
        if data.len() >= DISPLAY_BYTES {
            return; // display pictures are not supported
        }
        let k = match kind {
            HidReport::Feature => Kind::Feature,
            _ => Kind::Output,
        };
        self.0.send(k, id, data);
    }

    fn get(&self, kind: HidReport, id: u8) -> Vec<u8> {
        let k = match kind {
            HidReport::Feature => Kind::Feature,
            _ => Kind::Input,
        };
        self.0.get(k, id)
    }
}

/// The running manager thread.
pub struct HidManager {
    cmd: Sender<Cmd>,
    state: Arc<Mutex<HidState>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl HidManager {
    /// Start looking for devices.
    pub fn start(
        ctl: Ctl,
        ui: Sender<MidiUi>,
        cfg: config::HidConfig,
        repaint: impl Fn() + Send + 'static,
    ) -> Self {
        let (cmd, rx) = crossbeam_channel::unbounded();
        let state = Arc::new(Mutex::new(HidState::default()));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (st, sp) = (state.clone(), stop.clone());
        let join = std::thread::Builder::new()
            .name("cratedeck-hid-manager".into())
            .spawn(move || run(ctl, ui, cfg, rx, st, sp, repaint))
            .ok();
        Self {
            cmd,
            state,
            stop,
            join,
        }
    }

    /// A copy of what the page shows.
    pub fn state(&self) -> HidState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Tell the thread something.
    pub fn send(&self, c: Cmd) {
        let _ = self.cmd.send(c);
    }
}

impl Drop for HidManager {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn recordings_dir() -> PathBuf {
    config::config_dir().join("hid-recordings")
}

fn save_recording(rec: hid_ctl::rec::Recording, ids: &str) -> Option<PathBuf> {
    let dir = recordings_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("{}-{ts}.hidrec", ids.replace(':', "-")));
    std::fs::write(&path, rec.to_text()).ok()?;
    Some(path)
}

#[allow(clippy::too_many_arguments)]
fn run(
    ctl: Ctl,
    ui: Sender<MidiUi>,
    mut cfg: config::HidConfig,
    rx: Receiver<Cmd>,
    state: Arc<Mutex<HidState>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    repaint: impl Fn(),
) {
    let mut sessions: HashMap<String, Session> = HashMap::new();
    let mut failed: HashMap<String, (Instant, Status)> = HashMap::new();
    let mut gone: HashMap<String, String> = HashMap::new();
    let mut mappings = find_mappings(&mapping_dirs());
    let mut last_maps = Instant::now();
    let mut last_scan = Instant::now() - SCAN_EVERY;
    let mut last_recording: Option<PathBuf> = None;
    let mut force = true;
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        // Commands from the page.
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Cmd::Rescan) => {
                force = true;
                failed.clear();
                mappings = find_mappings(&mapping_dirs());
            }
            Ok(Cmd::Enable(on)) => {
                cfg.enabled = on;
                force = true;
            }
            Ok(Cmd::Manual(ids, file)) => {
                match file {
                    Some(f) => cfg.manual.insert(ids, f),
                    None => cfg.manual.remove(&ids),
                };
                failed.clear();
                force = true;
            }
            Ok(Cmd::Record(key, on)) => {
                if let Some(s) = sessions.get(&key) {
                    let mut g = s.recorder.lock().unwrap();
                    if on {
                        *g = Some(Recorder::new(format!("{} {}", s.ids, s.name)));
                    } else if let Some(r) = g.take() {
                        last_recording = save_recording(r.finish(), &s.ids);
                    }
                }
                force = true;
            }
            Err(_) => {}
        }
        if last_maps.elapsed() > Duration::from_secs(20) {
            mappings = find_mappings(&mapping_dirs());
            last_maps = Instant::now();
        }
        if !force && last_scan.elapsed() < SCAN_EVERY {
            continue;
        }
        force = false;
        last_scan = Instant::now();

        // Switched off: let everything go.
        if !cfg.enabled {
            for (_, s) in sessions.drain() {
                s.stop();
            }
            publish(&state, vec![], &mappings, &last_recording, None);
            repaint();
            continue;
        }
        let devices = match device::enumerate() {
            Ok(d) => d,
            Err(e) => {
                publish(&state, vec![], &mappings, &last_recording, Some(e));
                repaint();
                continue;
            }
        };
        // Devices that went away, scripts that stopped.
        let present: Vec<&str> = devices.iter().map(|d| d.path.as_str()).collect();
        let dead: Vec<String> = sessions
            .iter()
            .filter(|(k, s)| {
                !present.contains(&k.as_str()) || !s.link.alive() || s.script_error().is_some()
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in dead {
            if let Some(s) = sessions.remove(&k) {
                let why = s
                    .script_error()
                    .unwrap_or_else(|| "getrennt / unplugged".to_string());
                gone.insert(k, why);
                s.stop();
            }
        }
        let mut rows: Vec<Row> = Vec::new();
        for d in &devices {
            let ids = ids_of(d);
            if let Some(s) = sessions.get(&d.path) {
                rows.push(Row {
                    key: d.path.clone(),
                    ids,
                    name: d.name.clone(),
                    mapping: Some(s.mapping.clone()),
                    status: Status::Running,
                    recording: s.recorder.lock().map(|g| g.is_some()).unwrap_or(false),
                    reports: s.reports.load(std::sync::atomic::Ordering::Relaxed),
                });
                continue;
            }
            let Some(m) = pick_mapping(d, &mappings, &cfg.manual) else {
                // Only devices that look like controllers are listed.
                if d.usage_page >= 0xFF00 || hints::KNOWN_VENDORS.iter().any(|v| v.0 == d.vendor_id)
                {
                    rows.push(Row {
                        key: d.path.clone(),
                        ids,
                        name: d.name.clone(),
                        mapping: None,
                        status: Status::NoMapping,
                        recording: false,
                        reports: 0,
                    });
                }
                continue;
            };
            let mut row = Row {
                key: d.path.clone(),
                ids: ids.clone(),
                name: d.name.clone(),
                mapping: Some(m.name.clone()),
                status: Status::Stopped(String::new()),
                recording: false,
                reports: 0,
            };
            if let Some((at, st)) = failed.get(&d.path) {
                if at.elapsed() < RETRY_AFTER {
                    row.status = st.clone();
                    rows.push(row);
                    continue;
                }
            }
            match open_session(d, m, &ctl, &ui) {
                Ok(s) => {
                    row.status = Status::Running;
                    gone.remove(&d.path);
                    failed.remove(&d.path);
                    sessions.insert(d.path.clone(), s);
                }
                Err(e) => {
                    let st = match hints::classify(&e) {
                        Access::Other => Status::Error(e),
                        a => Status::Denied(a),
                    };
                    failed.insert(d.path.clone(), (Instant::now(), st.clone()));
                    row.status = st;
                }
            }
            rows.push(row);
        }
        // Remember devices that were running and are gone (shown until they
        // come back).
        for (k, why) in &gone {
            if !devices.iter().any(|d| &d.path == k) {
                rows.push(Row {
                    key: k.clone(),
                    ids: String::new(),
                    name: String::new(),
                    mapping: None,
                    status: Status::Stopped(why.clone()),
                    recording: false,
                    reports: 0,
                });
            }
        }
        rows.sort_by(|a, b| a.name.cmp(&b.name).then(a.key.cmp(&b.key)));
        publish(&state, rows, &mappings, &last_recording, None);
        repaint();
    }
    for (_, s) in sessions.drain() {
        s.stop();
    }
}

fn publish(
    state: &Arc<Mutex<HidState>>,
    rows: Vec<Row>,
    mappings: &[HidMapping],
    last: &Option<PathBuf>,
    err: Option<String>,
) {
    if let Ok(mut s) = state.lock() {
        s.rows = rows;
        s.mappings = mappings
            .iter()
            .map(|m| (m.name.clone(), m.file.clone(), m.matches.is_empty()))
            .collect();
        s.last_recording = last.clone();
        s.scan_error = err;
    }
}

fn open_session(
    d: &DeviceInfo,
    m: &HidMapping,
    ctl: &Ctl,
    ui: &Sender<MidiUi>,
) -> Result<Session, String> {
    let xml = std::fs::read_to_string(m.dir.join(&m.file)).map_err(|e| e.to_string())?;
    let recorder: Arc<Mutex<Option<Recorder>>> = Arc::new(Mutex::new(None));
    let tx_cell: Arc<Mutex<Option<Sender<Msg>>>> = Arc::new(Mutex::new(None));
    let reports = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (rec2, tx2, rep2) = (recorder.clone(), tx_cell.clone(), reports.clone());
    let link = Arc::new(Link::open(d, move |r| {
        rep2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut g) = rec2.lock() {
            if let Some(rc) = g.as_mut() {
                rc.push(&r);
            }
        }
        if let Ok(g) = tx2.lock() {
            if let Some(tx) = g.as_ref() {
                let _ = tx.try_send(Msg::Hid(r));
            }
        }
    })?);
    let (out_tx, _out_rx) = crossbeam_channel::bounded::<Vec<u8>>(16);
    let (ctl2, ui2, io) = (ctl.clone(), ui.clone(), Arc::new(LinkIo(link.clone())));
    let handle = bridge::spawn(xml, m.dir.clone(), move || {
        AppBackend::new(ctl2, ui2, out_tx).with_hid(io)
    });
    if let Ok(mut g) = tx_cell.lock() {
        *g = Some(handle.tx.clone());
    }
    tracing::info!("HID: {} läuft mit Mapping {}", d.name, m.name);
    Ok(Session {
        link,
        script: Some(handle),
        mapping: m.name.clone(),
        recorder,
        ids: ids_of(d),
        name: d.name.clone(),
        reports,
    })
}

/// Does `dir` contain a file with this name? (used by the page)
#[allow(dead_code)]
pub fn has_file(dir: &Path, name: &str) -> bool {
    dir.join(name).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/mixxx");

    fn dev(v: u16, p: u16, page: u16, iface: i32) -> DeviceInfo {
        DeviceInfo {
            vendor_id: v,
            product_id: p,
            usage_page: page,
            usage: 1,
            interface_number: iface,
            path: "x".into(),
            name: "n".into(),
        }
    }

    #[test]
    fn the_s2_mk3_mapping_is_found_and_recognises_its_device() {
        let maps = find_mappings(&[PathBuf::from(DIR)]);
        let m = maps
            .iter()
            .find(|m| m.name == "Traktor Kontrol S2 MK3")
            .expect("mapping found");
        assert_eq!(m.file, "Traktor Kontrol S2 MK3.hid.xml");
        let none = Default::default();
        let hit = pick_mapping(&dev(0x17cc, 0x1710, 0xff01, 3), &maps, &none);
        assert_eq!(hit.map(|m| m.file.as_str()), Some(m.file.as_str()));
        // Another interface of the same device is not the HID interface.
        assert!(pick_mapping(&dev(0x17cc, 0x1710, 0xff01, 0), &maps, &none).is_none());
        assert!(pick_mapping(&dev(0x1234, 0x1710, 0xff01, 3), &maps, &none).is_none());
    }

    #[test]
    fn a_mapping_chosen_by_hand_wins() {
        let maps = find_mappings(&[PathBuf::from(DIR)]);
        let mut manual = std::collections::BTreeMap::new();
        manual.insert(
            "06f8:b105".to_string(),
            "Traktor Kontrol S2 MK3.hid.xml".to_string(),
        );
        let hit = pick_mapping(&dev(0x06f8, 0xb105, 0xff00, 0), &maps, &manual);
        assert_eq!(hit.map(|m| m.name.as_str()), Some("Traktor Kontrol S2 MK3"));
    }
}
