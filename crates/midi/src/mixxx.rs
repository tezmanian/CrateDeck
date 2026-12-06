//! Mixxx controller mappings (`*.midi.xml`): reading, translating to a
//! CrateDeck [`Mapping`] with a coverage report, and writing a simple
//! mapping back as Mixxx XML.
//!
//! Mixxx is GPL-2.0-or-later; its mappings keep their origin and licence
//! (`Preset::author`, `source` of the imported mapping). Only the XML part is
//! translated here. Controls bound to scripts (`script-binding`) are not run
//! by this module; they are counted in the coverage report as "script".

use quick_xml::events::Event;
use quick_xml::reader::Reader;

use crate::{
    Binding, ControlMode, Mapping, MidiKey, MidiKind, OutputBinding, OutputKind, RelEncoding,
};

pub mod export;
pub mod table;

/// A script file of a mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFile {
    /// File name.
    pub filename: String,
    /// Prefix of the functions in it (`functionprefix`).
    pub prefix: String,
}

/// A `<control>` of the XML.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    /// Mixxx group, e.g. `[Channel1]`.
    pub group: String,
    /// Control name or script function.
    pub key: String,
    /// Status byte (0x90 …).
    pub status: u8,
    /// Note or CC number.
    pub midino: u8,
    /// Options in lower case (`normal`, `invert`, `soft-takeover` …).
    pub options: Vec<String>,
}

/// An `<output>` (LED) of the XML.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    /// Mixxx group.
    pub group: String,
    /// Control name.
    pub key: String,
    /// Status byte.
    pub status: u8,
    /// Note or CC number.
    pub midino: u8,
    /// Value sent when the control is in range.
    pub on: u8,
    /// Value sent otherwise.
    pub off: u8,
    /// Lower end of the range that counts as on.
    pub minimum: f32,
    /// Upper end.
    pub maximum: f32,
}

/// A parsed Mixxx mapping file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Preset {
    /// Name.
    pub name: String,
    /// Author.
    pub author: String,
    /// Description.
    pub description: String,
    /// Forum link.
    pub forums: String,
    /// Wiki link.
    pub wiki: String,
    /// `controller id` (device name).
    pub controller_id: String,
    /// Script files.
    pub scripts: Vec<ScriptFile>,
    /// Controls.
    pub controls: Vec<Control>,
    /// Outputs.
    pub outputs: Vec<Output>,
    /// Defaults of the mapping's settings (`<settings><option …>`).
    pub settings: Vec<(String, Setting)>,
    /// HID devices the mapping is for (`<product protocol="hid" …/>`).
    pub hid: Vec<HidMatch>,
}

/// The value of a setting as a script gets it from `engine.getSetting`.
#[derive(Debug, Clone, PartialEq)]
pub enum Setting {
    /// `type="boolean"`.
    Bool(bool),
    /// `type="integer"` / `"real"`.
    Num(f64),
    /// `type="enum"` (the value text) and anything else.
    Text(String),
}

/// How a HID device is recognised (`None` = any).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HidMatch {
    /// Vendor id.
    pub vendor_id: u16,
    /// Product id.
    pub product_id: u16,
    /// Usage page.
    pub usage_page: Option<u16>,
    /// Usage.
    pub usage: Option<u16>,
    /// Interface number.
    pub interface_number: Option<i32>,
}

/// Errors reading a mapping.
#[derive(Debug, thiserror::Error)]
pub enum MixxxError {
    /// Not valid XML.
    #[error("Ungültiges XML: {0}")]
    Xml(String),
    /// Not a Mixxx MIDI mapping.
    #[error("Das ist kein Mixxx-MIDI-Mapping")]
    NotMixxx,
}

/// A number as Mixxx writes it: `0x90` or decimal.
pub fn parse_number(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u32::from_str_radix(h, 16).ok().map(f64::from);
    }
    s.parse().ok()
}

fn byte(s: &str) -> Option<u8> {
    let v = parse_number(s)?;
    (0.0..=255.0).contains(&v).then_some(v as u8)
}

/// Record the default of a finished `<option>`.
fn push_setting(
    p: &mut Preset,
    s: (String, String, String, Option<String>),
    first: Option<String>,
) {
    let (var, ty, default, enum_default) = s;
    if var.is_empty() {
        return;
    }
    let v = match ty.as_str() {
        "boolean" => Setting::Bool(default == "true"),
        "integer" | "real" => Setting::Num(parse_number(&default).unwrap_or(0.0)),
        _ => match enum_default.or(first) {
            Some(t) => Setting::Text(t),
            None => Setting::Text(default),
        },
    };
    p.settings.push((var, v));
}

/// Read a `*.midi.xml` (root `MixxxControllerPreset` or the older
/// `MixxxMIDIPreset`).
pub fn parse_xml(text: &str) -> Result<Preset, MixxxError> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);
    let mut p = Preset::default();
    let mut path: Vec<String> = Vec::new();
    let mut root_ok = false;
    let mut cur_control: Option<Control> = None;
    let mut cur_output: Option<Output> = None;
    let mut options = false;
    // Settings: (variable, type, default attribute, enum default so far).
    let mut cur_setting: Option<(String, String, String, Option<String>)> = None;
    let mut value_default = false;
    let mut first_value: Option<String> = None;
    loop {
        let ev = reader
            .read_event()
            .map_err(|e| MixxxError::Xml(e.to_string()))?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                let name = e.name().as_ref().to_string();
                if path.is_empty() {
                    root_ok = name == "MixxxControllerPreset" || name == "MixxxMIDIPreset";
                    if !root_ok {
                        return Err(MixxxError::NotMixxx);
                    }
                }
                let attr = |k: &str| -> String {
                    e.attributes()
                        .flatten()
                        .find(|a| a.key.as_ref() == k)
                        .map(|a| a.value.to_string())
                        .unwrap_or_default()
                };
                if name == "product" || name == "controller" {
                    let num = |k: &str| parse_number(&attr(k));
                    let vendor = num("vendor_id").or_else(|| num("vendor"));
                    let product = num("product_id").or_else(|| num("product"));
                    if let (Some(v), Some(pr)) = (vendor, product) {
                        p.hid.push(HidMatch {
                            vendor_id: v as u16,
                            product_id: pr as u16,
                            usage_page: num("usage_page").map(|x| x as u16),
                            usage: num("usage").map(|x| x as u16),
                            interface_number: num("interface_number").map(|x| x as i32),
                        });
                    }
                }
                if name == "option" && path.iter().any(|x| x == "settings") {
                    cur_setting = Some((attr("variable"), attr("type"), attr("default"), None));
                    first_value = None;
                    if empty {
                        if let Some(s) = cur_setting.take() {
                            push_setting(&mut p, s, None);
                        }
                    }
                }
                if name == "value" && cur_setting.is_some() {
                    value_default = attr("default") == "true";
                }
                match name.as_str() {
                    "controller" => p.controller_id = attr("id"),
                    "file" => p.scripts.push(ScriptFile {
                        filename: attr("filename"),
                        prefix: attr("functionprefix"),
                    }),
                    "control" => {
                        cur_control = Some(Control {
                            group: String::new(),
                            key: String::new(),
                            status: 0,
                            midino: 0,
                            options: Vec::new(),
                        })
                    }
                    "output" => {
                        cur_output = Some(Output {
                            group: String::new(),
                            key: String::new(),
                            status: 0,
                            midino: 0,
                            on: 0x7F,
                            off: 0,
                            minimum: 0.0,
                            maximum: 1.0,
                        })
                    }
                    "options" => options = !empty,
                    n if options && cur_control.is_some() => {
                        if let Some(c) = cur_control.as_mut() {
                            c.options.push(n.to_ascii_lowercase());
                        }
                    }
                    _ => {}
                }
                if !empty {
                    path.push(name);
                }
            }
            Event::End(_) => match path.pop().as_deref() {
                Some("control") => {
                    if let Some(c) = cur_control.take() {
                        p.controls.push(c);
                    }
                }
                Some("output") => {
                    if let Some(o) = cur_output.take() {
                        p.outputs.push(o);
                    }
                }
                Some("options") => options = false,
                Some("option") => {
                    if let Some(s) = cur_setting.take() {
                        let first = first_value.take();
                        push_setting(&mut p, s, first);
                    }
                }
                _ => {}
            },
            Event::Text(ref t) => {
                let text = t
                    .xml_content(quick_xml::XmlVersion::Implicit1_0)
                    .trim()
                    .to_string();
                let Some(leaf) = path.last().cloned() else {
                    continue;
                };
                let parent = path.len().checked_sub(2).map(|i| path[i].as_str());
                if leaf == "value" && parent == Some("option") {
                    if let Some(s) = cur_setting.as_mut() {
                        if first_value.is_none() {
                            first_value = Some(text.clone());
                        }
                        if value_default {
                            s.3 = Some(text.clone());
                        }
                    }
                    value_default = false;
                }
                match (parent, leaf.as_str()) {
                    (Some("info"), "name") => p.name = text,
                    (Some("info"), "author") => p.author = text,
                    (Some("info"), "description") => p.description = text,
                    (Some("info"), "forums") => p.forums = text,
                    (Some("info"), "wiki") => p.wiki = text,
                    (Some("control"), k) => {
                        if let Some(c) = cur_control.as_mut() {
                            match k {
                                "group" => c.group = text,
                                "key" => c.key = text,
                                "status" => c.status = byte(&text).unwrap_or(0),
                                "midino" => c.midino = byte(&text).unwrap_or(0),
                                _ => {}
                            }
                        }
                    }
                    (Some("output"), k) => {
                        if let Some(o) = cur_output.as_mut() {
                            match k {
                                "group" => o.group = text,
                                "key" => o.key = text,
                                "status" => o.status = byte(&text).unwrap_or(0),
                                "midino" => o.midino = byte(&text).unwrap_or(0),
                                "on" => o.on = byte(&text).unwrap_or(0x7F),
                                "off" => o.off = byte(&text).unwrap_or(0),
                                "minimum" => o.minimum = parse_number(&text).unwrap_or(0.0) as f32,
                                "maximum" => o.maximum = parse_number(&text).unwrap_or(1.0) as f32,
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !root_ok {
        return Err(MixxxError::NotMixxx);
    }
    Ok(p)
}

/// Why a control or output was not translated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    /// `[Group] key` as in the file.
    pub what: String,
    /// Reason.
    pub reason: String,
}

/// State of the script layer for a mapping's scripts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ScriptLayer {
    /// Not connected / not tried: script entries do not count as supported.
    #[default]
    Inactive,
    /// The trial run of `init()` and the used functions passed.
    Ok,
    /// The trial run failed (message).
    Failed(String),
}

/// What came over and what did not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Coverage {
    /// Controls plus outputs in the file.
    pub total: usize,
    /// Translated to native bindings and LEDs.
    pub translated: usize,
    /// Bound to a script function (needs the script layer).
    pub script: usize,
    /// Not supported, with the reason.
    pub missing: Vec<Missing>,
    /// What the trial run of the scripts found.
    pub layer: ScriptLayer,
}

impl Coverage {
    /// Share of entries that work without the script layer (0..100).
    pub fn percent_native(&self) -> u32 {
        (self.translated * 100).checked_div(self.total).unwrap_or(0) as u32
    }

    /// Take over the result of the trial run: script entries count as
    /// supported only if the run was free of errors **and** every control
    /// the scripts used is known to CrateDeck.
    pub fn apply_probe(
        &mut self,
        passed: bool,
        error: Option<String>,
        missing_controls: &[String],
    ) {
        self.layer = if !passed {
            ScriptLayer::Failed(error.unwrap_or_else(|| "Skriptfehler".into()))
        } else if !missing_controls.is_empty() {
            ScriptLayer::Failed(format!(
                "{} Steuerungen fehlen: {}",
                missing_controls.len(),
                missing_controls
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        } else {
            ScriptLayer::Ok
        };
    }

    /// Share of entries that hang on scripts (0..100).
    pub fn percent_script(&self) -> u32 {
        (self.script * 100).checked_div(self.total).unwrap_or(0) as u32
    }

    /// Share that works: native entries, plus script entries only when the
    /// trial run of the scripts passed.
    pub fn percent_supported(&self) -> u32 {
        let n = if self.layer == ScriptLayer::Ok {
            self.translated + self.script
        } else {
            self.translated
        };
        (n * 100).checked_div(self.total).unwrap_or(0) as u32
    }

    /// "20 % native – 59 % need the script layer (not active yet) – …"
    pub fn summary(&self, english: bool) -> String {
        let list: Vec<&str> = self
            .missing
            .iter()
            .take(8)
            .map(|m| m.what.as_str())
            .collect();
        let none = 100 - self.percent_native().min(100) - self.percent_script().min(100);
        let (n, s) = (self.percent_native(), self.percent_script());
        let tail = list.join(", ");
        match (&self.layer, english) {
            (ScriptLayer::Ok, true) => format!(
                "{} % supported ({n} % native, {s} % by script, trial run passed) – {} missing: {tail}",
                self.percent_supported(),
                self.missing.len()
            ),
            (ScriptLayer::Ok, false) => format!(
                "{} % unterstützt ({n} % nativ, {s} % per Skript, Probelauf bestanden) – {} fehlen: {tail}",
                self.percent_supported(),
                self.missing.len()
            ),
            (ScriptLayer::Failed(e), true) => format!(
                "{n} % supported natively – {s} % by script failed the trial run ({e}) – {none} % without counterpart – {} missing: {tail}",
                self.missing.len()
            ),
            (ScriptLayer::Failed(e), false) => format!(
                "{n} % nativ unterstützt – {s} % per Skript, Probelauf fehlgeschlagen ({e}) – {none} % ohne Gegenstück – {} fehlen: {tail}",
                self.missing.len()
            ),
            (ScriptLayer::Inactive, true) => format!(
                "{n} % supported natively – {s} % need the script layer (not active yet) – {none} % without counterpart – {} missing: {tail}",
                self.missing.len()
            ),
            (ScriptLayer::Inactive, false) => format!(
                "{n} % nativ unterstützt – {s} % brauchen die Skriptschicht (noch nicht aktiv) – {none} % ohne Gegenstück – {} fehlen: {tail}",
                self.missing.len()
            ),
        }
    }
}

/// The result of translating a preset.
#[derive(Debug, Clone)]
pub struct Imported {
    /// Native mapping (controls bound to scripts are left out).
    pub mapping: Mapping,
    /// Coverage report.
    pub coverage: Coverage,
    /// Controls that need the script layer: (group, function).
    pub script_controls: Vec<(String, String)>,
}

fn key_of(status: u8, midino: u8) -> Option<MidiKey> {
    let kind = match status & 0xF0 {
        0x80 | 0x90 => MidiKind::Note,
        0xB0 => MidiKind::Cc,
        0xE0 => MidiKind::PitchBend,
        _ => return None,
    };
    Some(MidiKey {
        kind,
        channel: status & 0x0F,
        number: if kind == MidiKind::PitchBend {
            0
        } else {
            midino
        },
    })
}

/// Translate a preset: bindings and LEDs from the XML, a coverage report.
pub fn import(p: &Preset) -> Imported {
    let mut m = Mapping {
        name: if p.name.is_empty() {
            p.controller_id.clone()
        } else {
            p.name.clone()
        },
        author: p.author.clone(),
        version: "Mixxx".into(),
        source: format!(
            "Mixxx controller mapping '{}' by {} (GPL-2.0-or-later){}",
            p.name,
            p.author,
            if p.forums.is_empty() {
                String::new()
            } else {
                format!(", {}", p.forums)
            }
        ),
        ..Default::default()
    };
    if !p.controller_id.is_empty() {
        m.devices.push(p.controller_id.clone());
    }
    let mut cov = Coverage {
        total: p.controls.len() + p.outputs.len(),
        ..Default::default()
    };
    let mut script_controls = Vec::new();
    let has = |c: &Control, o: &str| c.options.iter().any(|x| x == o);
    for c in &p.controls {
        let what = format!("{} {}", c.group, c.key);
        if has(c, "script-binding") {
            cov.script += 1;
            script_controls.push((c.group.clone(), c.key.clone()));
            continue;
        }
        // The low half of a 14-bit pair is merged into the high half.
        if has(c, "fourteen-bit-lsb") {
            cov.translated += 1;
            continue;
        }
        let Some(key) = key_of(c.status, c.midino) else {
            cov.missing.push(Missing {
                what,
                reason: format!("Nachricht 0x{:02X} nicht unterstützt", c.status),
            });
            continue;
        };
        let Some(tr) = table::control(&c.group, &c.key) else {
            cov.missing.push(Missing {
                what,
                reason: "Steuerung gibt es in CrateDeck nicht".into(),
            });
            continue;
        };
        // Mode and encoding from the options.
        let rel = [
            "rot64",
            "rot64inv",
            "rot64fast",
            "diff",
            "selectknob",
            "spread64",
            "herc-jog",
        ]
        .iter()
        .find(|o| has(c, o));
        let mode = match (tr.kind, rel) {
            (table::Kind::Relative, _) | (_, Some(_)) => ControlMode::Relative,
            (table::Kind::Button, _) => ControlMode::Button,
            (table::Kind::Absolute, None) => {
                if key.kind == MidiKind::Note {
                    ControlMode::Button
                } else {
                    ControlMode::Absolute
                }
            }
        };
        let mut b = Binding::new(key, &tr.target, mode);
        b.encoding = match rel.copied() {
            Some("rot64" | "rot64inv" | "rot64fast" | "spread64") => RelEncoding::Offset64,
            _ => RelEncoding::TwosComplement,
        };
        b.invert = has(c, "invert") || has(c, "rot64inv");
        b.soft_takeover = has(c, "soft-takeover");
        if has(c, "fourteen-bit-msb") {
            let lsb = p.controls.iter().find(|l| {
                has(l, "fourteen-bit-lsb")
                    && l.group == c.group
                    && l.key == c.key
                    && l.status == c.status
            });
            match lsb {
                Some(l) => b.cc_lsb = Some(l.midino),
                None => {
                    cov.missing.push(Missing {
                        what,
                        reason: "14-Bit ohne Gegenstück (LSB) in der Datei".into(),
                    });
                    continue;
                }
            }
        }
        m.bindings.push(b);
        cov.translated += 1;
    }
    for o in &p.outputs {
        let what = format!("{} {}", o.group, o.key);
        let (Some(key), Some(tr)) = (key_of(o.status, o.midino), table::output(&o.group, &o.key))
        else {
            cov.missing.push(Missing {
                what,
                reason: "LED-Zustand gibt es in CrateDeck nicht".into(),
            });
            continue;
        };
        let mut ob = OutputBinding::new(&tr.state, key, o.on, o.off);
        if tr.level {
            ob.kind = OutputKind::Value;
            ob.min = o.off;
            ob.max = o.on;
        }
        m.outputs.push(ob);
        cov.translated += 1;
    }
    Imported {
        mapping: m,
        coverage: cov,
        script_controls,
    }
}

/// Things a CrateDeck mapping has that Mixxx XML cannot say (they are left
/// out of an export, the list is shown first).
pub fn export_losses(m: &Mapping) -> Vec<String> {
    let mut v = Vec::new();
    for b in &m.bindings {
        if b.layer == crate::Layer::Shift && table::reverse_control(&b.target).is_none() {
            continue;
        }
        if table::reverse_control(&b.target).is_none() && b.target != "shift" {
            v.push(b.target.clone());
        }
    }
    for o in &m.outputs {
        if table::reverse_output(&o.state).is_none() {
            v.push(format!("LED {}", o.state));
        }
    }
    if !m.on_connect.is_empty() || !m.on_disconnect.is_empty() || m.keep_alive.is_some() {
        v.push("on_connect / on_disconnect / keep_alive (braucht Skript)".into());
    }
    if m.follow_device_pad_mode {
        v.push("follow_device_pad_mode (braucht Skript)".into());
    }
    v.dedup();
    v
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A Mixxx XML for the simple parts of a mapping (buttons, knobs, 14-bit,
/// soft takeover, LEDs). Shift layers, pad modes and raw messages need a
/// script and are not written (see [`export_losses`]).
pub fn export_xml(m: &Mapping) -> String {
    let status = |k: &MidiKey, note_on: bool| -> u8 {
        let hi = match k.kind {
            MidiKind::Note => {
                if note_on {
                    0x90
                } else {
                    0x80
                }
            }
            MidiKind::Cc => 0xB0,
            MidiKind::PitchBend => 0xE0,
        };
        hi | (k.channel & 0x0F)
    };
    let mut x = String::new();
    x.push_str("<?xml version='1.0' encoding='utf-8'?>\n");
    x.push_str(
        "<!--\n  Exported from CrateDeck. Licence: GPL-2.0-or-later (so that the mapping can be\n  submitted to Mixxx). By exporting you agree to this licence for this file.\n-->\n",
    );
    x.push_str("<MixxxControllerPreset mixxxVersion=\"2.3.0+\" schemaVersion=\"1\">\n  <info>\n");
    x.push_str(&format!("    <name>{}</name>\n", esc(&m.name)));
    x.push_str(&format!("    <author>{}</author>\n", esc(&m.author)));
    x.push_str("    <description>Exported from CrateDeck</description>\n  </info>\n");
    x.push_str(&format!(
        "  <controller id=\"{}\">\n    <controls>\n",
        esc(m.devices.first().map(String::as_str).unwrap_or(&m.name))
    ));
    for b in &m.bindings {
        if b.layer == crate::Layer::Shift || b.ignore || b.pad_mode.is_some() {
            continue;
        }
        let Some((group, key)) = table::reverse_control(&b.target) else {
            continue;
        };
        let mut opts = Vec::new();
        if b.cc_lsb.is_some() {
            opts.push("fourteen-bit-msb");
        }
        if b.invert {
            opts.push("invert");
        }
        if b.mode == ControlMode::Relative {
            opts.push(match b.encoding {
                RelEncoding::Offset64 => "rot64",
                _ => "diff",
            });
        }
        if b.soft_takeover && b.mode == ControlMode::Absolute {
            opts.push("soft-takeover");
        }
        if opts.is_empty() {
            opts.push("normal");
        }
        let mut entry = |st: u8, no: u8, o: &[&str]| {
            x.push_str(&format!(
                "      <control>\n        <group>{}</group>\n        <key>{}</key>\n        <status>0x{:02X}</status>\n        <midino>0x{:02X}</midino>\n        <options>{}</options>\n      </control>\n",
                esc(&group),
                esc(key),
                st,
                no,
                o.iter().map(|n| format!("<{n}/>")).collect::<String>()
            ));
        };
        entry(status(&b.key, true), b.key.number, &opts);
        if let Some(l) = b.cc_lsb {
            let mut o2: Vec<&str> = vec!["fourteen-bit-lsb"];
            if b.soft_takeover {
                o2.push("soft-takeover");
            }
            entry(status(&b.key, true), l, &o2);
        }
    }
    x.push_str("    </controls>\n    <outputs>\n");
    for o in &m.outputs {
        let Some((group, key)) = table::reverse_output(&o.state) else {
            continue;
        };
        x.push_str(&format!(
            "      <output>\n        <group>{}</group>\n        <key>{}</key>\n        <status>0x{:02X}</status>\n        <midino>0x{:02X}</midino>\n        <on>0x{:02X}</on>\n        <off>0x{:02X}</off>\n        <minimum>0.5</minimum>\n      </output>\n",
            esc(&group),
            esc(key),
            status(&o.key, true),
            o.key.number,
            o.on,
            o.off
        ));
    }
    x.push_str("    </outputs>\n  </controller>\n</MixxxControllerPreset>\n");
    x
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn a_hid_mapping_names_its_device_and_settings() {
        let p = parse_xml(include_str!(
            "../../../tests/data/mixxx/Traktor Kontrol S2 MK3.hid.xml"
        ))
        .unwrap();
        assert_eq!(p.name, "Traktor Kontrol S2 MK3");
        assert_eq!(
            p.hid,
            vec![HidMatch {
                vendor_id: 0x17cc,
                product_id: 0x1710,
                usage_page: Some(0xff01),
                usage: Some(1),
                interface_number: Some(3),
            }]
        );
        assert_eq!(p.scripts.len(), 2);
        assert_eq!(p.scripts[1].prefix, "TraktorS2MK3");
        assert!(p.controls.is_empty());
    }

    #[test]
    fn setting_defaults_are_read() {
        let xml = r#"<MixxxControllerPreset><info><name>S</name></info><settings>
<option variable="flag" type="boolean" default="true" label="x"/>
<option variable="n" type="integer" default="7" min="0" max="9" label="n"/>
<option variable="mode" type="enum" label="m"><value label="A">A</value><value label="B" default="true">B</value></option>
<option variable="first" type="enum" label="f"><value label="A">AA</value><value label="B">BB</value></option>
</settings><controller id="C"/></MixxxControllerPreset>"#;
        let p = parse_xml(xml).unwrap();
        let get = |k: &str| p.settings.iter().find(|s| s.0 == k).map(|s| s.1.clone());
        assert_eq!(get("flag"), Some(Setting::Bool(true)));
        assert_eq!(get("n"), Some(Setting::Num(7.0)));
        assert_eq!(get("mode"), Some(Setting::Text("B".into())));
        assert_eq!(get("first"), Some(Setting::Text("AA".into())));
    }
    const STARLIGHT: &str =
        include_str!("../../../tests/data/mixxx/Hercules DJControl Starlight.midi.xml");
    const FLX4: &str = include_str!("../../../tests/data/mixxx/Pioneer-DDJ-FLX4.midi.xml");
    const MIXTRACK: &str =
        include_str!("../../../tests/data/mixxx/Numark Mixtrack Pro FX.midi.xml");

    #[test]
    fn real_mixxx_files_parse() {
        let s = parse_xml(STARLIGHT).unwrap();
        assert_eq!(s.name, "Hercules DJControl Starlight");
        assert_eq!(s.controller_id, "DJControl Starlight");
        assert!(s.author.contains("Hercules Technical Support"));
        assert!(!s.scripts.is_empty());
        assert!(s.scripts.iter().any(|f| f.filename.contains("Starlight")));
        assert!(s.controls.len() > 70 && !s.outputs.is_empty());
        // The first Mixxx control of the file: crossfader.
        let c = s.controls.iter().find(|c| c.key == "crossfader").unwrap();
        assert_eq!(
            (c.group.as_str(), c.status, c.midino),
            ("[Master]", 0xB0, 0)
        );
        let f = parse_xml(FLX4).unwrap();
        assert!(f.name.contains("FLX4") && f.controls.len() > 200);
        assert!(parse_xml(MIXTRACK).unwrap().controls.len() > 50);
        assert!(matches!(parse_xml("<html/>"), Err(MixxxError::NotMixxx)));
        assert!(parse_xml("<a><b></a>").is_err());
    }

    #[test]
    fn options_become_binding_fields() {
        let xml = r#"<MixxxControllerPreset><info><name>T</name></info><controller id="Dev"><controls>
<control><group>[Channel1]</group><key>volume</key><status>0xB0</status><midino>0x07</midino><options><fourteen-bit-msb/><soft-takeover/></options></control>
<control><group>[Channel1]</group><key>volume</key><status>0xB0</status><midino>0x27</midino><options><fourteen-bit-lsb/><soft-takeover/></options></control>
<control><group>[Channel1]</group><key>rate</key><status>0xB0</status><midino>0x01</midino><options><invert/></options></control>
<control><group>[Channel1]</group><key>jog</key><status>0xB0</status><midino>0x02</midino><options><rot64/></options></control>
<control><group>[Channel2]</group><key>jog</key><status>0xB1</status><midino>0x02</midino><options><rot64inv/></options></control>
<control><group>[Library]</group><key>MoveVertical</key><status>0xB0</status><midino>0x40</midino><options><selectknob/></options></control>
<control><group>[Channel1]</group><key>play</key><status>0x90</status><midino>0x0B</midino><options><normal/></options></control>
<control><group>[Channel1]</group><key>DJC.wheelTouch</key><status>0x90</status><midino>0x08</midino><options><script-binding/></options></control>
<control><group>[Channel1]</group><key>quantize</key><status>0x90</status><midino>0x09</midino><options><normal/></options></control>
<control><group>[Master]</group><key>crossfader</key><status>0xB0</status><midino>0x00</midino><options><normal/></options></control>
</controls><outputs>
<output><group>[Channel1]</group><key>play_indicator</key><status>0x90</status><midino>0x0B</midino><on>0x7F</on><off>0x00</off></output>
<output><group>[Channel1]</group><key>VuMeter</key><status>0xB0</status><midino>0x02</midino><on>0x7F</on><off>0x00</off></output>
<output><group>[Channel1]</group><key>weird</key><status>0x90</status><midino>0x03</midino></output>
</outputs></controller></MixxxControllerPreset>"#;
        let imp = import(&parse_xml(xml).unwrap());
        let m = &imp.mapping;
        let b = |t: &str| {
            m.bindings
                .iter()
                .find(|b| b.target == t)
                .unwrap_or_else(|| panic!("{t}"))
        };
        let vol = b("deck1.volume");
        assert_eq!(
            (vol.key.number, vol.cc_lsb, vol.soft_takeover),
            (7, Some(0x27), true)
        );
        assert_eq!(vol.mode, ControlMode::Absolute);
        let rate = b("deck1.pitch");
        assert!(rate.invert && !rate.soft_takeover);
        let jog1 = b("deck1.jog_bend");
        assert_eq!(
            (jog1.mode, jog1.encoding, jog1.invert),
            (ControlMode::Relative, RelEncoding::Offset64, false)
        );
        let jog2 = b("deck2.jog_bend");
        assert!(jog2.invert, "rot64inv turns the steps round");
        assert_eq!(b("library.browse").encoding, RelEncoding::TwosComplement);
        assert_eq!(b("deck1.play").mode, ControlMode::Button);
        assert_eq!(b("mixer.crossfader").key.channel, 0);
        // Coverage: 10 controls + 3 outputs.
        let c = &imp.coverage;
        assert_eq!(c.total, 13);
        assert_eq!(c.script, 1);
        assert_eq!(
            imp.script_controls,
            vec![("[Channel1]".to_string(), "DJC.wheelTouch".to_string())]
        );
        // LSB (merged) + 7 translated controls + 2 LEDs.
        assert_eq!(c.translated, 9 + 1);
        assert_eq!(c.missing.len(), 2, "{:?}", c.missing);
        assert!(c.missing.iter().any(|x| x.what == "[Channel1] quantize"));
        assert!(c.missing.iter().any(|x| x.what == "[Channel1] weird"));
        let vu = m.outputs.iter().find(|o| o.state == "side1.vu").unwrap();
        assert_eq!(vu.kind, OutputKind::Value);
        assert!(c.summary(false).contains("fehlen") && c.summary(true).contains("missing"));
        assert_eq!(m.devices, vec!["Dev".to_string()]);
    }

    #[test]
    fn coverage_numbers_are_honest_with_and_without_the_script_layer() {
        let mut c = Coverage {
            total: 100,
            translated: 20,
            script: 59,
            missing: vec![Missing {
                what: "[Library] x".into(),
                reason: "r".into(),
            }],
            layer: ScriptLayer::Inactive,
        };
        // Scripts not connected: only the native 20 % count.
        assert_eq!(
            (
                c.percent_native(),
                c.percent_script(),
                c.percent_supported()
            ),
            (20, 59, 20)
        );
        let s = c.summary(false);
        assert!(s.starts_with("20 % nativ unterstützt"), "{s}");
        assert!(
            s.contains("59 % brauchen die Skriptschicht (noch nicht aktiv)")
                && s.contains("21 % ohne Gegenstück"),
            "{s}"
        );
        assert!(c.summary(true).contains("20 % supported natively"));
        // A failed trial run does not make them count either.
        c.layer = ScriptLayer::Failed("init: Fehler".into());
        assert_eq!(c.percent_supported(), 20);
        assert!(c.summary(false).contains("Probelauf fehlgeschlagen"));
        // Only a passed trial run counts script entries as supported.
        c.layer = ScriptLayer::Ok;
        assert_eq!(c.percent_supported(), 79);
        assert!(c.summary(false).starts_with("79 % unterstützt"));
    }

    #[test]
    fn script_entries_count_when_the_trial_passed_and_all_controls_are_known() {
        let mut c = Coverage {
            total: 100,
            translated: 20,
            script: 59,
            ..Default::default()
        };
        c.apply_probe(true, None, &[]);
        assert_eq!(c.layer, ScriptLayer::Ok);
        assert_eq!(c.percent_supported(), 79);
        // The run passed but the scripts use controls CrateDeck lacks.
        c.apply_probe(true, None, &["[Channel1] foo".to_string()]);
        assert!(matches!(c.layer, ScriptLayer::Failed(ref m) if m.contains("[Channel1] foo")));
        assert_eq!(c.percent_supported(), 20);
        // The run failed.
        c.apply_probe(false, Some("init: kaputt".into()), &[]);
        assert!(matches!(c.layer, ScriptLayer::Failed(ref m) if m.contains("kaputt")));
        assert_eq!(c.percent_supported(), 20);
    }

    #[test]
    fn the_router_reads_inverted_controls_the_other_way() {
        let mut b = Binding::new(
            MidiKey {
                kind: MidiKind::Cc,
                channel: 0,
                number: 1,
            },
            "x.y",
            ControlMode::Absolute,
        );
        b.invert = true;
        b.soft_takeover = false;
        let m = Mapping {
            bindings: vec![b],
            ..Default::default()
        };
        let mut r = crate::compiled::Router::new(m, |_| Some(()));
        let mut got = Vec::new();
        r.handle(&crate::parse(&[0xB0, 1, 127]).unwrap(), |_, h| {
            got.push(h.value)
        });
        assert!(got[0].abs() < 1e-6);
    }

    #[test]
    fn real_starlight_mapping_translates_what_it_can() {
        let imp = import(&parse_xml(STARLIGHT).unwrap());
        let c = &imp.coverage;
        assert_eq!(
            c.total,
            parse_xml(STARLIGHT).unwrap().controls.len()
                + parse_xml(STARLIGHT).unwrap().outputs.len()
        );
        assert_eq!(c.translated + c.script + c.missing.len(), c.total);
        // Plain controls come over with the numbers of the file.
        let play = imp
            .mapping
            .bindings
            .iter()
            .find(|b| b.target == "deck1.play")
            .unwrap();
        assert_eq!(
            (play.key.kind, play.key.channel, play.key.number),
            (MidiKind::Note, 1, 7)
        );
        let pitch = imp
            .mapping
            .bindings
            .iter()
            .find(|b| b.target == "deck1.pitch")
            .unwrap();
        assert_eq!(
            (pitch.key.number, pitch.cc_lsb, pitch.soft_takeover),
            (8, Some(40), true)
        );
        assert!(c.script > 5, "the jog wheels and Shift are scripts");
        assert!(imp.mapping.source.contains("GPL-2.0-or-later"));
    }

    #[test]
    fn export_and_reimport_give_the_same_bindings() {
        let native = Mapping::parse(include_str!(
            "../../../mappings/hercules-djcontrol-starlight.toml"
        ))
        .unwrap();
        let xml = export_xml(&native);
        assert!(xml.contains("GPL-2.0-or-later"));
        let back = import(&parse_xml(&xml).unwrap());
        assert!(
            back.coverage.missing.is_empty(),
            "{:?}",
            back.coverage.missing
        );
        // Every simple (normal-layer, no pad mode) binding that has a Mixxx
        // counterpart comes back with the same control and target.
        let mut n = 0;
        for b in &native.bindings {
            if b.layer == crate::Layer::Shift
                || b.ignore
                || b.pad_mode.is_some()
                || table::reverse_control(&b.target).is_none()
            {
                continue;
            }
            // side1/side2 come back as deck1/deck2.
            let want = b
                .target
                .replace("side1.", "deck1.")
                .replace("side2.", "deck2.");
            let got = back
                .mapping
                .bindings
                .iter()
                .find(|x| x.key == b.key && x.target == want)
                .unwrap_or_else(|| panic!("{} lost", b.target));
            assert_eq!((got.mode, got.cc_lsb), (b.mode, b.cc_lsb), "{}", b.target);
            n += 1;
        }
        assert!(n >= 15, "{n} bindings compared");
        assert!(
            !export_losses(&native).is_empty(),
            "pad modes and raw messages are listed"
        );
        for o in &native.outputs {
            if let Some((_g, _)) = table::reverse_output(&o.state) {
                assert!(
                    back.mapping.outputs.iter().any(|x| x.key == o.key),
                    "LED {}",
                    o.state
                );
            }
        }
    }

    /// Survey over a folder of Mixxx mappings (set CRATEDECK_MIXXX_DIR):
    /// `cargo test -p midi mixxx::tests::survey -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn survey() {
        let Ok(dir) = std::env::var("CRATEDECK_MIXXX_DIR") else {
            return;
        };
        let (mut files, mut ok, mut tot, mut native, mut script) = (0, 0, 0, 0, 0);
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let Ok(text) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            files += 1;
            match parse_xml(&text) {
                Ok(p) => {
                    ok += 1;
                    let c = import(&p).coverage;
                    tot += c.total;
                    native += c.translated;
                    script += c.script;
                }
                Err(err) => println!("FAIL {:?}: {err}", e.file_name()),
            }
        }
        println!("{ok}/{files} parse; entries {tot}: native {native}, script {script}");
    }
}
