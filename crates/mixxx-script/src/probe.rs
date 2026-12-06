//! Trial run of a Mixxx mapping: read the XML, load the script files,
//! call `init()` with a silent output, then every `script-binding` function
//! once with a typical value. Collects what fails and what is missing, so the
//! coverage report can say honestly what works.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Instant;

use midi::mixxx::{self, MixxxError};

use crate::{library, HidReport, Host, Limits, Script};

type Reader = Box<dyn Fn(&str) -> Option<String>>;
type SharedReader = Rc<dyn Fn(&str) -> Option<String>>;

/// A silent output that remembers what the scripts did.
#[derive(Default)]
struct ProbeHost {
    values: BTreeMap<(String, String), f64>,
    used: BTreeSet<(String, String)>,
    short: usize,
    sysex: usize,
    hid: usize,
    hid_display: usize,
    read: Option<Reader>,
}

impl Host for ProbeHost {
    fn get_value(&mut self, g: &str, k: &str) -> f64 {
        self.used.insert((g.into(), k.into()));
        *self.values.get(&(g.into(), k.into())).unwrap_or(&0.0)
    }
    fn set_value(&mut self, g: &str, k: &str, v: f64) {
        self.used.insert((g.into(), k.into()));
        self.values.insert((g.into(), k.into()), v);
    }
    fn send_short(&mut self, _s: u8, _a: u8, _b: u8) {
        self.short += 1;
    }
    fn send_sysex(&mut self, _b: &[u8]) {
        self.sysex += 1;
    }
    fn log(&mut self, _t: &str) {}
    fn send_hid(&mut self, _kind: HidReport, _id: u8, data: &[u8]) {
        // Screens (jog displays) take whole pictures: such big reports are
        // counted as display data, which is not supported.
        if data.len() >= 256 {
            self.hid_display += 1;
        } else {
            self.hid += 1;
        }
    }
    fn get_hid(&mut self, _kind: HidReport, _id: u8) -> Vec<u8> {
        if matches!(_kind, HidReport::Feature) {
            vec![0; 32]
        } else {
            vec![0; 256]
        }
    }
    fn include_source(&mut self, name: &str) -> Option<String> {
        self.read.as_ref().and_then(|r| r(name))
    }
}

/// Result of a trial run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProbeResult {
    /// Name of the mapping.
    pub name: String,
    /// Script files loaded.
    pub files: usize,
    /// First error of loading or `init()`, if any.
    pub init_error: Option<String>,
    /// `script-binding` functions called without error.
    pub handlers_ok: usize,
    /// Handlers that failed: (function, message).
    pub handlers_failed: Vec<(String, String)>,
    /// `engine.*` functions the scripts need that are not rebuilt.
    pub unsupported: Vec<String>,
    /// Mixxx controls the scripts touched that CrateDeck has no counterpart for.
    pub missing_controls: Vec<String>,
    /// Messages the scripts sent during the run: (short, sysex).
    pub sent: (usize, usize),
    /// HID reports the scripts sent (without display data).
    pub hid_sent: usize,
    /// Big reports (display pictures) that were dropped – not supported.
    pub hid_display: usize,
    /// HID input reports fed to `incomingData` without an error.
    pub hid_in_ok: usize,
}

impl ProbeResult {
    /// Did loading, `init()` and all handlers run without an error?
    pub fn passed(&self) -> bool {
        self.init_error.is_none() && self.handlers_failed.is_empty()
    }
}

/// Run the trial. `read` returns the text of a file of the mapping by
/// (relative) name; the shared Mixxx libraries are built in.
pub fn probe(
    xml: &str,
    read: impl Fn(&str) -> Option<String> + 'static,
) -> Result<ProbeResult, MixxxError> {
    probe_with(xml, Rc::new(read), true)
}

fn probe_with(xml: &str, read: SharedReader, auto_common: bool) -> Result<ProbeResult, MixxxError> {
    let preset = mixxx::parse_xml(xml)?;
    let mut r = ProbeResult {
        name: preset.name.clone(),
        ..Default::default()
    };
    let host = Rc::new(RefCell::new(ProbeHost::default()));
    let r2 = read.clone();
    host.borrow_mut().read = Some(Box::new(move |n| r2(n)));
    let script = match Script::new(host.clone(), Limits::default()) {
        Ok(s) => s,
        Err(e) => {
            r.init_error = Some(e.to_string());
            return Ok(r);
        }
    };
    script.set_settings(preset.settings.clone());
    // Mixxx always loads the common script functions first.
    if auto_common
        && !preset
            .scripts
            .iter()
            .any(|f| f.filename.ends_with("common-controller-scripts.js"))
    {
        let sources: Vec<String> = preset
            .scripts
            .iter()
            .filter_map(|f| {
                library(&f.filename)
                    .map(str::to_string)
                    .or_else(|| read(&f.filename))
            })
            .collect();
        let clash = crate::clashing_names(&sources);
        let common = if clash.is_empty() {
            crate::COMMON_SCRIPTS.to_string()
        } else {
            crate::common_without(&clash)
        };
        if let Err(e) = script.eval(&common) {
            r.init_error = Some(format!("common-controller-scripts.js: {e}"));
            return Ok(r);
        }
    }
    r.hid_display += preset
        .scripts
        .iter()
        .filter(|f| f.filename.ends_with(".qml"))
        .count();
    for f in preset
        .scripts
        .iter()
        .filter(|f| !f.filename.ends_with(".qml"))
    {
        let src = library(&f.filename)
            .map(str::to_string)
            .or_else(|| read(&f.filename));
        let Some(src) = src else {
            r.init_error = Some(format!("Skriptdatei {} fehlt", f.filename));
            return Ok(r);
        };
        if let Err(e) = script.eval(&src) {
            r.init_error = Some(format!("{}: {e}", f.filename));
            r.unsupported = script.unsupported();
            return Ok(r);
        }
        r.files += 1;
    }
    let with_prefix = |name: &str, prefix: &str| -> String {
        if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}.{name}")
        }
    };
    let prefix = preset
        .scripts
        .iter()
        .map(|f| f.prefix.as_str())
        .find(|p| !p.is_empty())
        .unwrap_or("");
    let init = with_prefix("init", prefix);
    if script.has_function(&init) {
        if let Err(e) = script.call_init(&init, &preset.controller_id) {
            r.init_error = Some(format!("init: {e}"));
        }
    }
    for c in preset
        .controls
        .iter()
        .filter(|c| c.options.iter().any(|o| o == "script-binding"))
    {
        let path = if script.has_function(&c.key) {
            c.key.clone()
        } else {
            with_prefix(&c.key, prefix)
        };
        if !script.has_function(&path) {
            r.handlers_failed
                .push((c.key.clone(), "Funktion fehlt im Skript".into()));
            continue;
        }
        let mut res =
            script.call_handler(&path, c.status & 0x0F, c.midino, 0x7F, c.status, &c.group);
        if res.is_ok() && c.status & 0xF0 == 0x90 {
            res = script.call_handler(&path, c.status & 0x0F, c.midino, 0x00, c.status, &c.group);
        }
        match res {
            Ok(()) => r.handlers_ok += 1,
            Err(e) => r.handlers_failed.push((c.key.clone(), e.to_string())),
        }
    }
    // HID mappings: typical input reports through incomingData().
    let is_hid = !preset.hid.is_empty()
        || (preset.controls.is_empty()
            && script.has_function(&with_prefix("incomingData", prefix)));
    if is_hid && r.files > 0 {
        let path = if script.has_function(&with_prefix("incomingData", prefix)) {
            with_prefix("incomingData", prefix)
        } else {
            "incomingData".to_string()
        };
        if script.has_function(&path) {
            let mut with_id = vec![0u8; 64];
            with_id[0] = 1;
            for report in [vec![0u8; 64], with_id, vec![0u8; 128]] {
                match script.call_incoming(&path, &report) {
                    Ok(()) => r.hid_in_ok += 1,
                    Err(e) => r
                        .handlers_failed
                        .push(("incomingData".into(), e.to_string())),
                }
            }
        } else {
            r.handlers_failed
                .push(("incomingData".into(), "Funktion fehlt im Skript".into()));
        }
    }
    let _ = script.poll(Instant::now());
    let _ = script.tick(Instant::now() + std::time::Duration::from_secs(10));
    let sd = with_prefix("shutdown", prefix);
    if script.has_function(&sd) {
        if let Err(e) = script.call(&sd, &[]) {
            r.handlers_failed.push(("shutdown".into(), e.to_string()));
        }
    }
    r.unsupported = script.unsupported();
    let h = host.borrow();
    r.sent = (h.short, h.sysex);
    r.hid_sent = h.hid;
    r.hid_display += h.hid_display;
    r.missing_controls = h
        .used
        .iter()
        .filter(|(g, k)| {
            mixxx::table::control(g, k).is_none()
                && mixxx::table::output(g, k).is_none()
                && !mixxx::table::readable(g, k)
        })
        .map(|(g, k)| format!("{g} {k}"))
        .collect();
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/mixxx/");

    fn run(xml: &str) -> ProbeResult {
        probe(
            &std::fs::read_to_string(format!("{DIR}{xml}")).unwrap(),
            |n| std::fs::read_to_string(format!("{DIR}{n}")).ok(),
        )
        .unwrap()
    }

    #[test]
    fn the_starlight_mapping_runs_through_the_trial() {
        let r = run("Hercules DJControl Starlight.midi.xml");
        assert!(r.files >= 2, "{r:?}");
        assert!(r.passed(), "{r:?}");
        assert!(r.handlers_ok > 5);
        assert!(r.sent.0 > 0, "init sets the lights: {r:?}");
    }

    #[test]
    fn the_flx4_script_sends_its_keep_alive_sysex_from_a_timer() {
        let r = run("Pioneer-DDJ-FLX4.midi.xml");
        assert!(r.passed(), "{r:?}");
        // The script starts a timer in init(); ten seconds later it has
        // sent the keep-alive SysEx through midi.sendSysexMsg.
        assert!(r.sent.1 > 0, "no SysEx sent: {r:?}");
    }

    #[test]
    fn a_hanging_or_broken_mapping_script_is_reported_not_fatal() {
        let xml = r#"<MixxxControllerPreset><info><name>Bad</name></info><controller id="B"><scriptfiles><file filename="bad.js" functionprefix="Bad"/></scriptfiles><controls>
<control><group>[Channel1]</group><key>Bad.hang</key><status>0x90</status><midino>1</midino><options><script-binding/></options></control>
<control><group>[Channel1]</group><key>Bad.ok</key><status>0xB0</status><midino>2</midino><options><script-binding/></options></control>
</controls></controller></MixxxControllerPreset>"#;
        let src = "Bad = {}; Bad.hang = function () { while (true) {} }; Bad.ok = function () {};";
        let r = probe(xml, move |_| Some(src.to_string())).unwrap();
        assert!(!r.passed());
        assert_eq!(r.handlers_ok, 1, "the next handler still ran: {r:?}");
        assert_eq!(r.handlers_failed.len(), 1);
    }

    /// Trial run over the Mixxx HID mappings (`*.hid.xml` and their scripts in
    /// one folder): `CRATEDECK_MIXXX_HID_DIR=… cargo test -p mixxx-script
    /// survey_hid -- --ignored --nocapture` prints one table row per mapping.
    #[test]
    #[ignore]
    fn survey_hid() {
        let Ok(dir) = std::env::var("CRATEDECK_MIXXX_HID_DIR") else {
            return;
        };
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".hid.xml"))
            .collect();
        names.sort_by_key(|e| e.file_name());
        println!("| Mapping | Dateien | init + Reports | Handler-Fehler | Reports gesendet | Display verworfen | fehlende engine-Funktionen |");
        let (mut ok, total) = (0, names.len());
        for e in names {
            let text = std::fs::read_to_string(e.path()).unwrap();
            let d = dir.clone();
            let r = probe(&text, move |n| {
                std::fs::read_to_string(format!("{d}/{n}")).ok()
            })
            .unwrap();
            if r.passed() {
                ok += 1;
            }
            let why = r
                .init_error
                .clone()
                .or_else(|| {
                    r.handlers_failed
                        .first()
                        .map(|h| format!("{}: {}", h.0, h.1))
                })
                .unwrap_or_else(|| "ok".into());
            println!(
                "| {} | {} | {} ({} Reports) | {} | {} | {} | {} |",
                r.name,
                r.files,
                if r.passed() { "bestanden" } else { "FEHLER" },
                r.hid_in_ok,
                why.chars().take(110).collect::<String>().replace('|', "/"),
                r.hid_sent,
                r.hid_display,
                r.unsupported.join(", ")
            );
        }
        println!("BESTANDEN {ok}/{total}");
    }

    /// Survey over all Mixxx mappings (set both folders):
    /// `cargo test -p mixxx-script survey -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn survey() {
        let (Ok(xmls), Ok(scripts)) = (
            std::env::var("CRATEDECK_MIXXX_DIR"),
            std::env::var("CRATEDECK_MIXXX_SCRIPTS"),
        ) else {
            return;
        };
        let (mut files, mut passed, mut clean) = (0, 0, 0);
        let mut unsupported: BTreeMap<String, usize> = BTreeMap::new();
        let mut missing: BTreeMap<String, usize> = BTreeMap::new();
        for e in std::fs::read_dir(&xmls).unwrap().flatten() {
            let Ok(text) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            files += 1;
            let sc = scripts.clone();
            let r = match probe(&text, move |n| {
                std::fs::read_to_string(format!("{sc}/{n}")).ok()
            }) {
                Ok(r) => r,
                Err(err) => {
                    println!("XML {:?}: {err}", e.file_name());
                    continue;
                }
            };
            for u in &r.unsupported {
                *unsupported.entry(u.clone()).or_default() += 1;
            }
            for m in &r.missing_controls {
                *missing.entry(m.clone()).or_default() += 1;
            }
            if r.passed() && r.missing_controls.is_empty() {
                clean += 1;
            }
            if r.passed() {
                passed += 1;
            } else {
                let why = r
                    .init_error
                    .clone()
                    .or_else(|| {
                        r.handlers_failed
                            .first()
                            .map(|h| format!("{}: {}", h.0, h.1))
                    })
                    .unwrap_or_default();
                println!(
                    "FAIL {:?}: {}",
                    e.file_name(),
                    why.chars().take(120).collect::<String>()
                );
            }
        }
        println!("PASSED {passed}/{files}, of which all controls known: {clean}");
        let mut u: Vec<_> = unsupported.into_iter().collect();
        u.sort_by_key(|x| std::cmp::Reverse(x.1));
        println!("MISSING FUNCTIONS: {u:?}");
        let mut m: Vec<_> = missing.into_iter().collect();
        m.sort_by_key(|x| std::cmp::Reverse(x.1));
        m.truncate(25);
        println!("MISSING CONTROLS (top): {m:?}");
    }
}
