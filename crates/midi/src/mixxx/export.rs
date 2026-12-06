//! Export of a CrateDeck mapping as a Mixxx mapping **with a generated
//! script**: the XML carries what Mixxx can say by itself; the script
//! (readable, commented) carries the Shift layer, jog scratch/bend, LEDs that
//! blink or show a level, and the raw messages (`on_connect`,
//! `on_disconnect`, `keep_alive`).
//!
//! Licence of the result: GPL-2.0-or-later (see the header).

use std::collections::BTreeMap;

use super::table;
use crate::{Binding, ControlMode, Layer, Mapping, MidiKey, MidiKind, OutputKind, RelEncoding};

/// The result of an export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    /// The `*.midi.xml` text.
    pub xml: String,
    /// File name of the script (next to the XML).
    pub script_name: String,
    /// The script.
    pub script: String,
    /// What has no counterpart in Mixxx and was left out.
    pub losses: Vec<String>,
}

fn status(k: &MidiKey) -> u8 {
    (match k.kind {
        MidiKind::Note => 0x90,
        MidiKind::Cc => 0xB0,
        MidiKind::PitchBend => 0xE0,
    }) | (k.channel & 0x0F)
}

fn ident(name: &str) -> String {
    let s: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if s.is_empty() || s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("CD{s}")
    } else {
        s
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn js_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn deck_number(target: &str) -> Option<usize> {
    let head = target.split('.').next()?;
    match head {
        "side1" => Some(1),
        "side2" => Some(2),
        h => h.strip_prefix("deck").and_then(|n| n.parse().ok()),
    }
}

/// JS expression for the steps of an encoder message.
fn delta(enc: RelEncoding) -> &'static str {
    match enc {
        RelEncoding::TwosComplement => "(value < 64 ? value : value - 128)",
        RelEncoding::Offset64 => "(value - 64)",
        RelEncoding::SignBit => "((value & 0x40) ? -(value & 0x3F) : (value & 0x3F))",
    }
}

/// JS statements for what a binding does (`down` = pressed, `value`,
/// `group` are in scope).
fn action_js(b: &Binding, m: &Mapping, losses: &mut Vec<String>) -> Option<String> {
    let t = b.target.as_str();
    let n = deck_number(t);
    let name = t.rsplit('.').next().unwrap_or("");
    if let (Some(n), "jog_touch") = (n, name) {
        let ticks = m.jog.ticks_per_rev;
        return Some(format!(
            "if (down) {{ engine.scratchEnable({n}, {ticks}, 33 + 1/3, 1.0/8, (1.0/8)/32); }} else {{ engine.scratchDisable({n}); }}"
        ));
    }
    if let (Some(n), "jog") = (n, name) {
        let d = delta(b.encoding);
        return Some(format!(
            "var d = {d}; if (engine.isScratching({n})) {{ engine.scratchTick({n}, d); }} else {{ engine.setValue('[Channel{n}]', 'jog', d); }}"
        ));
    }
    if let (Some(n), "jog_bend") = (n, name) {
        return Some(format!(
            "engine.setValue('[Channel{n}]', 'jog', {});",
            delta(b.encoding)
        ));
    }
    if let (Some(n), "jog_seek") = (n, name) {
        return Some(format!(
            "var d = {}; engine.scratchTick({n}, d * 4);",
            delta(b.encoding)
        ));
    }
    let (g, k) = table::reverse_control(t)?;
    let tr = table::control(&g, k)?;
    Some(match (tr.kind, b.mode) {
        (table::Kind::Relative, _) => format!(
            "engine.setValue({}, {}, {});",
            js_str(&g),
            js_str(k),
            delta(b.encoding)
        ),
        (table::Kind::Absolute, _) => {
            if b.cc_lsb.is_some() {
                losses.push(format!("{t} (14-Bit mit Shift-Variante)"));
                return None;
            }
            format!(
                "engine.setParameter({}, {}, value / 127);",
                js_str(&g),
                js_str(k)
            )
        }
        (table::Kind::Button, _) => {
            let toggles = ["play", "sync", "keylock", "pfl", "slip", "reverse"];
            if toggles.contains(&name) {
                format!(
                    "if (down) {{ engine.setValue({g}, {k}, engine.getValue({g}, {k}) ? 0 : 1); }}",
                    g = js_str(&g),
                    k = js_str(k)
                )
            } else {
                format!(
                    "engine.setValue({}, {}, down ? 1 : 0);",
                    js_str(&g),
                    js_str(k)
                )
            }
        }
    })
}

/// Export `m`.
pub fn export(m: &Mapping) -> Export {
    let prefix = ident(&m.name);
    let script_name = format!("{prefix}.js");
    let mut losses: Vec<String> = Vec::new();
    // Group bindings by control: a normal one and (maybe) a Shift one.
    let mut by_key: BTreeMap<(u8, u8, u8), Vec<&Binding>> = BTreeMap::new();
    for b in m.bindings.iter().filter(|b| !b.ignore) {
        let k = &b.key;
        by_key.entry((status(k), k.number, 0)).or_default().push(b);
    }
    let mut controls = String::new();
    let mut js = String::new();
    let mut n_handlers = 0;
    let mut xml_control = |st: u8, no: u8, g: &str, key: &str, opts: &str| {
        controls.push_str(&format!(
            "      <control>\n        <group>{}</group>\n        <key>{}</key>\n        <status>0x{st:02X}</status>\n        <midino>0x{no:02X}</midino>\n        <options>{opts}</options>\n      </control>\n",
            esc(g),
            esc(key)
        ));
    };
    for ((st, no, _), list) in &by_key {
        let shift_b = list.iter().find(|b| b.layer == Layer::Shift);
        let normal_b = list.iter().find(|b| b.layer == Layer::Normal);
        // The Shift button itself.
        if list.iter().any(|b| b.target.starts_with("shift")) {
            js.push_str(&format!(
                "// Shift button: remember whether it is held.\n{prefix}.shift = function (channel, control, value, status, group) {{\n    {prefix}.shifted = (value > 0 && status >= 0x90);\n}};\n\n"
            ));
            xml_control(
                *st,
                *no,
                "[Master]",
                &format!("{prefix}.shift"),
                "<script-binding/>",
            );
            continue;
        }
        let b = match (normal_b, shift_b) {
            (Some(b), None) | (None, Some(b)) => *b,
            (Some(b), Some(_)) => *b,
            (None, None) => continue,
        };
        // Simple: a plain control Mixxx can express itself.
        let simple = shift_b.is_none()
            && b.pad_mode.is_none()
            && !b.invert
            && matches!(table::reverse_control(&b.target), Some((g, k)) if table::control(&g, k).is_some_and(|t| t.kind != table::Kind::Relative))
            && !b.target.contains("jog");
        if simple {
            let Some((g, k)) = table::reverse_control(&b.target) else {
                continue;
            };
            let mut opts = String::new();
            if b.cc_lsb.is_some() {
                opts.push_str("<fourteen-bit-msb/>");
            }
            if b.soft_takeover && b.mode == ControlMode::Absolute {
                opts.push_str("<soft-takeover/>");
            }
            if opts.is_empty() {
                opts.push_str("<normal/>");
            }
            xml_control(*st, *no, &g, k, &opts);
            if let Some(l) = b.cc_lsb {
                let o = if b.soft_takeover {
                    "<fourteen-bit-lsb/><soft-takeover/>"
                } else {
                    "<fourteen-bit-lsb/>"
                };
                xml_control(*st, l, &g, k, o);
            }
            continue;
        }
        // A hot cue pad of the device's hot cue mode is a plain control, too.
        if let (Some(pm), Some(p)) = (
            b.pad_mode.as_deref(),
            b.target
                .rsplit('.')
                .next()
                .and_then(|x| x.strip_prefix("pad_")),
        ) {
            if pm == "hotcue" && shift_b.is_none() {
                if let (Some(n), Ok(k)) = (deck_number(&b.target), p.parse::<usize>()) {
                    if (1..=8).contains(&k) {
                        xml_control(
                            *st,
                            *no,
                            &format!("[Channel{n}]"),
                            &format!("hotcue_{k}_activate"),
                            "<normal/>",
                        );
                        continue;
                    }
                }
            }
            if shift_b.is_none() {
                if let (Some(n), Ok(k)) = (deck_number(&b.target), p.parse::<usize>()) {
                    let sizes = ["1", "2", "4", "8"];
                    if pm == "loop" && (1..=4).contains(&k) {
                        xml_control(
                            *st,
                            *no,
                            &format!("[Channel{n}]"),
                            &format!("beatloop_{}_toggle", sizes[k - 1]),
                            "<normal/>",
                        );
                        continue;
                    }
                    if pm == "sampler" && (1..=16).contains(&k) {
                        xml_control(
                            *st,
                            *no,
                            &format!("[Sampler{k}]"),
                            "cue_gotoandplay",
                            "<normal/>",
                        );
                        continue;
                    }
                }
            }
            losses.push(format!("{} ({pm}-Pad)", b.target));
            continue;
        }
        // Script: normal and Shift variants share the control.
        let mut body = String::new();
        let down = "var down = (value > 0 && status >= 0x90 && status < 0xA0) || (status >= 0xB0 && status < 0xC0 && value >= 64);";
        let normal = normal_b.and_then(|b| action_js(b, m, &mut losses));
        let shifted = shift_b.and_then(|b| action_js(b, m, &mut losses));
        if normal.is_none() && shifted.is_none() {
            losses.push(b.target.clone());
            continue;
        }
        body.push_str(&format!("    {down}\n"));
        match (normal, shifted) {
            (Some(a), Some(s)) => body.push_str(&format!(
                "    if ({prefix}.shifted) {{\n        {s}\n    }} else {{\n        {a}\n    }}\n"
            )),
            (Some(a), None) => body.push_str(&format!("    {a}\n")),
            (None, Some(s)) => body.push_str(&format!(
                "    if ({prefix}.shifted) {{\n        {s}\n    }}\n"
            )),
            (None, None) => {}
        }
        n_handlers += 1;
        let f = format!("h{n_handlers}");
        js.push_str(&format!(
            "// {} (status 0x{st:02X}, control 0x{no:02X})\n{prefix}.{f} = function (channel, control, value, status, group) {{\n{body}}};\n\n",
            list.iter().map(|b| b.target.as_str()).collect::<Vec<_>>().join(" / ")
        ));
        let g = shifted_group(b);
        xml_control(*st, *no, &g, &format!("{prefix}.{f}"), "<script-binding/>");
    }
    // LEDs.
    let mut outputs = String::new();
    let mut led_js = String::new();
    for o in &m.outputs {
        let plain =
            o.kind == OutputKind::OnOff && !o.blink && !o.base_light && o.layer == Layer::Normal;
        match (plain, table::reverse_output(&o.state)) {
            (true, Some((g, k))) => {
                outputs.push_str(&format!(
                    "      <output>\n        <group>{}</group>\n        <key>{}</key>\n        <status>0x{:02X}</status>\n        <midino>0x{:02X}</midino>\n        <on>0x{:02X}</on>\n        <off>0x{:02X}</off>\n        <minimum>0.5</minimum>\n      </output>\n",
                    esc(&g),
                    esc(k),
                    status(&o.key),
                    o.key.number,
                    o.on,
                    o.off
                ));
            }
            (_, Some((g, k))) if o.kind != OutputKind::Color && o.layer == Layer::Normal => {
                // Blink and level LEDs: the script follows the control.
                let st = status(&o.key);
                let (on, off, no) = (o.on, o.off, o.key.number);
                let body = if o.kind == OutputKind::Value {
                    format!("midi.sendShortMsg(0x{st:02X}, 0x{no:02X}, Math.round({min} + ({max} - {min}) * Math.min(1, Math.max(0, value))));", min = o.min, max = o.max)
                } else if o.blink {
                    format!("midi.sendShortMsg(0x{st:02X}, 0x{no:02X}, value ? 0x{on:02X} : 0x{off:02X}); // blinking: the light stays on here")
                } else {
                    format!("midi.sendShortMsg(0x{st:02X}, 0x{no:02X}, value ? 0x{on:02X} : 0x{off:02X});")
                };
                led_js.push_str(&format!(
                    "    engine.makeConnection({}, {}, function (value) {{ {body} }}).trigger();\n",
                    js_str(&g),
                    js_str(k)
                ));
            }
            _ => losses.push(format!("LED {}", o.state)),
        }
    }
    // Lifecycle: raw messages and the keep-alive timer.
    let bytes = |s: &str| -> Option<String> {
        let b = crate::raw::parse_hex(s)?;
        Some(if b[0] == 0xF0 {
            format!(
                "midi.sendSysexMsg([{}], {});",
                b.iter()
                    .map(|x| format!("0x{x:02X}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                b.len()
            )
        } else {
            format!(
                "midi.sendShortMsg(0x{:02X}, 0x{:02X}, 0x{:02X});",
                b[0],
                b[1],
                b.get(2).copied().unwrap_or(0)
            )
        })
    };
    let mut init = String::new();
    for r in m.on_connect.iter().filter(|r| r.light.is_empty()) {
        if let Some(c) = bytes(&r.data) {
            init.push_str(&format!("    {c}\n"));
        }
    }
    if m.on_connect.iter().any(|r| !r.light.is_empty()) {
        losses.push(
            "on_connect/on_disconnect mit Beleuchtungs-Auswahl (nur ohne Auswahl exportiert)"
                .into(),
        );
    }
    if let Some(k) = &m.keep_alive {
        if let Some(c) = bytes(&k.data) {
            init.push_str(&format!(
                "    // Keep-alive: sent again and again so the device keeps working.\n    {prefix}.keepAlive = engine.beginTimer({}, function () {{ {c} }});\n",
                (k.every_secs * 1000.0).max(1.0).round() as u64
            ));
        }
    }
    let mut shutdown = String::new();
    for r in m.on_disconnect.iter().filter(|r| r.light.is_empty()) {
        if let Some(c) = bytes(&r.data) {
            shutdown.push_str(&format!("    {c}\n"));
        }
    }
    let script = format!(
        "/**\n * {name} – Mixxx controller script exported from CrateDeck.\n *\n * Licence: GPL-2.0-or-later (so that it can be submitted to Mixxx).\n * Generated: the Shift layer, jog wheels, blinking/level LEDs and raw messages\n * of a CrateDeck mapping. Everything Mixxx can say in XML is in the .midi.xml.\n */\n\nvar {prefix} = {{}};\n{prefix}.shifted = false;\n\n{js}// Called by Mixxx when the controller is connected.\n{prefix}.init = function (id, debugging) {{\n{init}{led_js}}};\n\n// Called by Mixxx when the controller is let go.\n{prefix}.shutdown = function () {{\n    if ({prefix}.keepAlive) {{ engine.stopTimer({prefix}.keepAlive); }}\n{shutdown}}};\n",
        name = m.name
    );
    let xml = format!(
        "<?xml version='1.0' encoding='utf-8'?>\n<!--\n  Exported from CrateDeck. Licence: GPL-2.0-or-later (so that the mapping can be\n  submitted to Mixxx). By exporting you agree to this licence for this file.\n-->\n<MixxxControllerPreset mixxxVersion=\"2.3.0+\" schemaVersion=\"1\">\n  <info>\n    <name>{}</name>\n    <author>{}</author>\n    <description>Exported from CrateDeck</description>\n  </info>\n  <controller id=\"{}\">\n    <scriptfiles>\n      <file filename=\"{script_name}\" functionprefix=\"{prefix}\"/>\n    </scriptfiles>\n    <controls>\n{controls}    </controls>\n    <outputs>\n{outputs}    </outputs>\n  </controller>\n</MixxxControllerPreset>\n",
        esc(&m.name),
        esc(&m.author),
        esc(m.devices.first().map(String::as_str).unwrap_or(&m.name))
    );
    losses.sort();
    losses.dedup();
    Export {
        xml,
        script_name,
        script,
        losses,
    }
}

/// The Mixxx group a script handler is registered under.
fn shifted_group(b: &Binding) -> String {
    match deck_number(&b.target) {
        Some(n) => format!("[Channel{n}]"),
        None => "[Master]".into(),
    }
}
