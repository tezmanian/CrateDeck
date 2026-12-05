//! # midi
//!
//! MIDI controller support for CrateDeck:
//! * device enumeration and input connections (`midir`, cross-platform),
//! * parsing of the messages DJ controllers send (notes, CCs, pitch bend,
//!   relative jog encoders),
//! * mappings from controls to application targets, persisted as TOML,
//! * MIDI learn.
//!
//! The crate does not know what a target *does*: targets are strings such as
//! `"deck1.play"` or `"mixer.crossfader"` that the application interprets.
//! The callback runs on the MIDI driver thread so the application can act on
//! a message without waiting for the next GUI frame.

use std::path::Path;

use midir::{MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use serde::{Deserialize, Serialize};

/// Message type of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MidiKind {
    /// Note on/off (buttons, pads).
    Note,
    /// Control change (knobs, faders, encoders).
    Cc,
    /// Pitch bend (14-bit faders).
    PitchBend,
}

/// Identifies one physical control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MidiKey {
    /// Message type.
    pub kind: MidiKind,
    /// MIDI channel 0..15.
    pub channel: u8,
    /// Note or controller number (0 for pitch bend).
    pub number: u8,
}

impl std::fmt::Display for MidiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            MidiKind::Note => write!(f, "Ch{} Note {}", self.channel + 1, self.number),
            MidiKind::Cc => write!(f, "Ch{} CC {}", self.channel + 1, self.number),
            MidiKind::PitchBend => write!(f, "Ch{} PitchBend", self.channel + 1),
        }
    }
}

/// A parsed incoming message.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MidiEvent {
    /// The control.
    pub key: MidiKey,
    /// Normalised value 0..1.
    pub value: f32,
    /// Raw 7-bit value (velocity / CC value).
    pub raw: u8,
    /// Button semantics: note-on with velocity > 0, or CC ≥ 64.
    pub pressed: bool,
}

impl MidiEvent {
    /// Interpret the raw value as a relative encoder step (two's complement
    /// around 64 as used by most jog wheels: 1..63 = +, 65..127 = −).
    pub fn relative(&self) -> i32 {
        let r = self.raw as i32;
        if r == 0 || r == 64 {
            0
        } else if r < 64 {
            r
        } else {
            r - 128
        }
    }
}

/// Parse raw MIDI bytes.
pub fn parse(msg: &[u8]) -> Option<MidiEvent> {
    let status = *msg.first()?;
    let channel = status & 0x0F;
    match status & 0xF0 {
        0x90 | 0x80 => {
            let number = *msg.get(1)?;
            let vel = *msg.get(2).unwrap_or(&0);
            let on = status & 0xF0 == 0x90 && vel > 0;
            Some(MidiEvent {
                key: MidiKey {
                    kind: MidiKind::Note,
                    channel,
                    number,
                },
                value: if on { vel as f32 / 127.0 } else { 0.0 },
                raw: if on { vel } else { 0 },
                pressed: on,
            })
        }
        0xB0 => {
            let number = *msg.get(1)?;
            let v = *msg.get(2)?;
            Some(MidiEvent {
                key: MidiKey {
                    kind: MidiKind::Cc,
                    channel,
                    number,
                },
                value: v as f32 / 127.0,
                raw: v,
                pressed: v >= 64,
            })
        }
        0xE0 => {
            let lsb = *msg.get(1)? as u16;
            let msb = *msg.get(2)? as u16;
            let v = (msb << 7) | lsb;
            Some(MidiEvent {
                key: MidiKey {
                    kind: MidiKind::PitchBend,
                    channel,
                    number: 0,
                },
                value: v as f32 / 16383.0,
                raw: msb as u8,
                pressed: v >= 8192,
            })
        }
        _ => None,
    }
}

/// How a binding interprets the control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlMode {
    /// Absolute value (faders, knobs).
    Absolute,
    /// Momentary button (press and release are both forwarded).
    Button,
    /// Relative encoder (jog wheels, endless knobs).
    Relative,
}

/// How a relative encoder (jog wheel) codes its steps in the 7-bit value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RelEncoding {
    /// Two's complement: 1..63 = +1..+63, 127..65 = −1..−63 (most devices).
    #[default]
    TwosComplement,
    /// Offset binary: 64 = no movement, 65 = +1, 63 = −1.
    Offset64,
    /// Sign bit: bit 6 set = negative, bits 0–5 = steps (65 = −1).
    SignBit,
}

impl RelEncoding {
    /// All encodings in display order.
    pub const ALL: [RelEncoding; 3] = [
        RelEncoding::TwosComplement,
        RelEncoding::Offset64,
        RelEncoding::SignBit,
    ];

    /// Steps of a raw 7-bit value (positive = clockwise).
    pub fn decode(self, raw: u8) -> i32 {
        let r = (raw & 0x7F) as i32;
        match self {
            RelEncoding::TwosComplement => {
                if r == 0 || r == 64 {
                    0
                } else if r < 64 {
                    r
                } else {
                    r - 128
                }
            }
            RelEncoding::Offset64 => r - 64,
            RelEncoding::SignBit => {
                if r & 0x40 != 0 {
                    -(r & 0x3F)
                } else {
                    r & 0x3F
                }
            }
        }
    }
}

/// One control → target assignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    /// The control.
    pub key: MidiKey,
    /// Application target, e.g. `"deck1.play"`.
    pub target: String,
    /// Interpretation.
    pub mode: ControlMode,
    /// Step coding of relative encoders (ignored for other modes).
    #[serde(default)]
    pub encoding: RelEncoding,
}

/// Jog wheel resolution and feel of a mapping.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct JogSettings {
    /// Steps the controller sends per full turn of the wheel.
    #[serde(default = "default_ticks_per_rev")]
    pub ticks_per_rev: f32,
    /// Seconds of audio one turn moves while scratching (1.8 s = a record
    /// at 33⅓ rpm).
    #[serde(default = "default_secs_per_rev")]
    pub secs_per_rev: f32,
}

fn default_ticks_per_rev() -> f32 {
    512.0
}

fn default_secs_per_rev() -> f32 {
    1.8
}

impl Default for JogSettings {
    fn default() -> Self {
        Self {
            ticks_per_rev: default_ticks_per_rev(),
            secs_per_rev: default_secs_per_rev(),
        }
    }
}

impl JogSettings {
    /// Seconds of audio per jog step.
    pub fn secs_per_tick(&self) -> f64 {
        self.secs_per_rev.clamp(0.1, 20.0) as f64 / self.ticks_per_rev.clamp(16.0, 16_384.0) as f64
    }
}

/// A message CrateDeck sends to the controller when a state changes.
/// `state` names what is shown, e.g. `"side1.deck3"` (left side controls
/// deck C) – sent with `on` when true, `off` when false.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputBinding {
    /// State name.
    pub state: String,
    /// Note or CC on this channel (1..16) and number.
    pub key: MidiKey,
    /// Value when the state is true.
    #[serde(default = "default_on")]
    pub on: u8,
    /// Value when the state is false.
    #[serde(default)]
    pub off: u8,
}

fn default_on() -> u8 {
    127
}

impl OutputBinding {
    /// Raw MIDI bytes for a state value.
    pub fn message(&self, active: bool) -> [u8; 3] {
        let ch = self.key.channel.clamp(1, 16) - 1;
        let status = match self.key.kind {
            MidiKind::Cc => 0xB0,
            _ => 0x90,
        } | ch;
        [
            status,
            self.key.number & 0x7F,
            if active { self.on } else { self.off } & 0x7F,
        ]
    }
}

/// A controller mapping.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    /// Display name.
    pub name: String,
    /// Bindings.
    #[serde(default)]
    pub bindings: Vec<Binding>,
    /// Feedback to the controller (LEDs), e.g. which deck a side controls.
    #[serde(default)]
    pub outputs: Vec<OutputBinding>,
    /// Jog wheel resolution and scratch sensitivity.
    #[serde(default)]
    pub jog: JogSettings,
}

/// Errors loading or saving mappings.
#[derive(Debug, thiserror::Error)]
pub enum MappingError {
    /// I/O.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// Parsing.
    #[error("{0}")]
    Parse(#[from] toml::de::Error),
    /// Serialising.
    #[error("{0}")]
    Serialize(#[from] toml::ser::Error),
}

impl Mapping {
    /// Bindings for a control.
    pub fn lookup(&self, key: &MidiKey) -> impl Iterator<Item = &Binding> {
        let k = *key;
        self.bindings.iter().filter(move |b| b.key == k)
    }

    /// MIDI learn: bind `key` to `target` (replacing earlier bindings of the
    /// same target and of the same control).
    pub fn learn(&mut self, key: MidiKey, target: &str, mode: ControlMode) {
        // A relearned encoder keeps its step coding.
        let encoding = self
            .bindings
            .iter()
            .find(|b| b.target == target)
            .map(|b| b.encoding)
            .unwrap_or_default();
        self.bindings.retain(|b| b.target != target && b.key != key);
        self.bindings.push(Binding {
            key,
            target: target.to_string(),
            mode,
            encoding,
        });
    }

    /// Set the step coding of a target's binding.
    pub fn set_encoding(&mut self, target: &str, encoding: RelEncoding) {
        for b in self.bindings.iter_mut().filter(|b| b.target == target) {
            b.encoding = encoding;
        }
    }

    /// Remove all bindings of a target.
    pub fn forget(&mut self, target: &str) {
        self.bindings.retain(|b| b.target != target);
    }

    /// Control bound to a target, if any.
    pub fn binding_for(&self, target: &str) -> Option<&Binding> {
        self.bindings.iter().find(|b| b.target == target)
    }

    /// Load from a TOML file.
    pub fn load(path: &Path) -> Result<Self, MappingError> {
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    /// Save as TOML.
    pub fn save(&self, path: &Path) -> Result<(), MappingError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, toml::to_string_pretty(self)?)?;
        Ok(())
    }

    /// A starting point for typical two-deck controllers that send notes on
    /// channel 1 (deck A) and 2 (deck B) and CCs for the mixer. Real devices
    /// differ, so this is meant to be adjusted with MIDI learn.
    pub fn generic_two_deck() -> Self {
        let mut m = Mapping {
            name: "Generic 2-Deck".into(),
            bindings: Vec::new(),
            outputs: Vec::new(),
            jog: JogSettings::default(),
        };
        let note = |ch: u8, n: u8| MidiKey {
            kind: MidiKind::Note,
            channel: ch,
            number: n,
        };
        let cc = |ch: u8, n: u8| MidiKey {
            kind: MidiKind::Cc,
            channel: ch,
            number: n,
        };
        for (ch, deck) in [(0u8, "deck1"), (1u8, "deck2")] {
            m.learn(note(ch, 0x0B), &format!("{deck}.play"), ControlMode::Button);
            m.learn(note(ch, 0x0C), &format!("{deck}.cue"), ControlMode::Button);
            m.learn(note(ch, 0x58), &format!("{deck}.sync"), ControlMode::Button);
            m.learn(note(ch, 0x1B), &format!("{deck}.pfl"), ControlMode::Button);
            for i in 0..8u8 {
                m.learn(
                    note(ch, i),
                    &format!("{deck}.hotcue{}", i + 1),
                    ControlMode::Button,
                );
            }
            m.learn(
                note(ch, 0x10),
                &format!("{deck}.autoloop"),
                ControlMode::Button,
            );
            m.learn(
                cc(ch, 0x13),
                &format!("{deck}.volume"),
                ControlMode::Absolute,
            );
            m.learn(
                cc(ch, 0x00),
                &format!("{deck}.pitch"),
                ControlMode::Absolute,
            );
            m.learn(cc(ch, 0x16), &format!("{deck}.gain"), ControlMode::Absolute);
            m.learn(
                cc(ch, 0x07),
                &format!("{deck}.eq_high"),
                ControlMode::Absolute,
            );
            m.learn(
                cc(ch, 0x0B),
                &format!("{deck}.eq_mid"),
                ControlMode::Absolute,
            );
            m.learn(
                cc(ch, 0x0F),
                &format!("{deck}.eq_low"),
                ControlMode::Absolute,
            );
            m.learn(
                cc(ch, 0x17),
                &format!("{deck}.filter"),
                ControlMode::Absolute,
            );
            m.learn(cc(ch, 0x22), &format!("{deck}.jog"), ControlMode::Relative);
            m.learn(
                note(ch, 0x36),
                &format!("{deck}.jog_touch"),
                ControlMode::Button,
            );
        }
        m.learn(cc(6, 0x1F), "mixer.crossfader", ControlMode::Absolute);
        m.learn(cc(6, 0x08), "mixer.master", ControlMode::Absolute);
        m.learn(cc(6, 0x0C), "mixer.cue_mix", ControlMode::Absolute);
        m
    }
}

/// Names of the available MIDI input ports.
pub fn list_inputs() -> Vec<String> {
    let Ok(input) = MidiInput::new("CrateDeck-scan") else {
        return Vec::new();
    };
    input
        .ports()
        .iter()
        .filter_map(|p| input.port_name(p).ok())
        .collect()
}

/// An open MIDI input. Dropping it closes the port.
pub struct InputConnection {
    /// Port name.
    pub name: String,
    _conn: MidiInputConnection<()>,
}

/// Open the input port `name`; `on_event` runs on the MIDI thread for every
/// parsed message.
pub fn connect<F>(name: &str, mut on_event: F) -> Result<InputConnection, String>
where
    F: FnMut(MidiEvent) + Send + 'static,
{
    let mut input = MidiInput::new("CrateDeck").map_err(|e| e.to_string())?;
    input.ignore(midir::Ignore::SysexAndTime);
    let port = input
        .ports()
        .into_iter()
        .find(|p| input.port_name(p).map(|n| n == name).unwrap_or(false))
        .ok_or_else(|| format!("MIDI-Port '{name}' nicht gefunden"))?;
    let conn = input
        .connect(
            &port,
            "cratedeck-in",
            move |_ts, bytes, _| {
                if let Some(ev) = parse(bytes) {
                    on_event(ev);
                }
            },
            (),
        )
        .map_err(|e| e.to_string())?;
    tracing::info!("MIDI verbunden: {name}");
    Ok(InputConnection {
        name: name.to_string(),
        _conn: conn,
    })
}

/// An open MIDI output (for LED feedback). Dropping it closes the port.
pub struct OutputConnection {
    conn: MidiOutputConnection,
}

impl OutputConnection {
    /// Send raw bytes (errors are ignored – LEDs are best effort).
    pub fn send(&mut self, bytes: &[u8]) {
        let _ = self.conn.send(bytes);
    }
}

/// Open the output port whose name matches the input `name` (most
/// controllers use the same name for both; a contained match is accepted).
pub fn connect_output(name: &str) -> Result<OutputConnection, String> {
    let out = MidiOutput::new("CrateDeck").map_err(|e| e.to_string())?;
    let ports = out.ports();
    let port = ports
        .iter()
        .find(|p| out.port_name(p).map(|n| n == name).unwrap_or(false))
        .or_else(|| {
            ports.iter().find(|p| {
                out.port_name(p)
                    .map(|n| n.contains(name) || name.contains(n.as_str()))
                    .unwrap_or(false)
            })
        })
        .cloned()
        .ok_or_else(|| format!("MIDI-Ausgang '{name}' nicht gefunden"))?;
    let conn = out
        .connect(&port, "cratedeck-out")
        .map_err(|e| e.to_string())?;
    Ok(OutputConnection { conn })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_mappings_load_and_outputs_encode() {
        // A mapping file from before LED outputs existed.
        let old = "name = \"Old\"
[[bindings]]
target = \"deck1.play\"
mode = \"Button\"
[bindings.key]
kind = \"Note\"
channel = 1
number = 11
";
        let m: Mapping = toml::from_str(old).unwrap();
        assert_eq!(m.bindings.len(), 1);
        assert!(m.outputs.is_empty());
        let o = OutputBinding {
            state: "side1.deck3".into(),
            key: MidiKey {
                kind: MidiKind::Note,
                channel: 2,
                number: 0x40,
            },
            on: 127,
            off: 0,
        };
        assert_eq!(o.message(true), [0x91, 0x40, 127]);
        assert_eq!(o.message(false), [0x91, 0x40, 0]);
    }

    #[test]
    fn parses_notes_and_ccs() {
        let e = parse(&[0x91, 60, 100]).unwrap();
        assert_eq!(
            e.key,
            MidiKey {
                kind: MidiKind::Note,
                channel: 1,
                number: 60
            }
        );
        assert!(e.pressed);
        let off = parse(&[0x91, 60, 0]).unwrap();
        assert!(!off.pressed);
        let off2 = parse(&[0x81, 60, 64]).unwrap();
        assert!(!off2.pressed);
        let cc = parse(&[0xB0, 7, 127]).unwrap();
        assert_eq!(cc.key.kind, MidiKind::Cc);
        assert!((cc.value - 1.0).abs() < 1e-6);
        let pb = parse(&[0xE0, 0, 64]).unwrap();
        assert!((pb.value - 0.5).abs() < 0.01);
        assert!(parse(&[0xF8]).is_none());
    }

    #[test]
    fn relative_encoder() {
        let mut e = parse(&[0xB0, 0x22, 1]).unwrap();
        assert_eq!(e.relative(), 1);
        e.raw = 127;
        assert_eq!(e.relative(), -1);
        e.raw = 64;
        assert_eq!(e.relative(), 0);
    }

    #[test]
    fn jog_encodings_decode_steps() {
        use RelEncoding::*;
        // (raw, two's complement, offset 64, sign bit)
        for (raw, tc, off, sb) in [
            (1u8, 1, -63, 1),
            (5, 5, -59, 5),
            (127, -1, 63, -63),
            (123, -5, 59, -59),
            (64, 0, 0, 0),
            (65, -63, 1, -1),
            (69, -59, 5, -5),
            (63, 63, -1, 63),
            (59, 59, -5, 59),
        ] {
            assert_eq!(TwosComplement.decode(raw), tc, "tc {raw}");
            assert_eq!(Offset64.decode(raw), off, "offset {raw}");
            assert_eq!(SignBit.decode(raw), sb, "sign bit {raw}");
        }
        // A 33⅓ rpm record: one turn of 512 steps = 1.8 s of audio.
        let j = JogSettings::default();
        assert!((j.secs_per_tick() * 512.0 - 1.8).abs() < 1e-6);
        // Old mappings without the new fields still load.
        let m: Mapping = toml::from_str(
            "name = \"x\"\n[[bindings]]\ntarget = \"deck1.jog\"\nmode = \"Relative\"\n[bindings.key]\nkind = \"Cc\"\nchannel = 0\nnumber = 34\n",
        )
        .unwrap();
        assert_eq!(m.bindings[0].encoding, TwosComplement);
        assert_eq!(m.jog, JogSettings::default());
    }

    #[test]
    fn learn_replaces_and_roundtrips() {
        let mut m = Mapping::default();
        let k1 = MidiKey {
            kind: MidiKind::Note,
            channel: 0,
            number: 1,
        };
        let k2 = MidiKey {
            kind: MidiKind::Note,
            channel: 0,
            number: 2,
        };
        m.learn(k1, "deck1.play", ControlMode::Button);
        m.learn(k2, "deck1.play", ControlMode::Button);
        assert_eq!(m.bindings.len(), 1);
        assert_eq!(m.binding_for("deck1.play").unwrap().key, k2);
        m.learn(k2, "deck1.cue", ControlMode::Button);
        assert_eq!(m.bindings.len(), 1);
        assert_eq!(m.lookup(&k2).count(), 1);
        let dir = std::env::temp_dir().join("cratedeck_midi_test");
        let p = dir.join("map.toml");
        m.save(&p).unwrap();
        assert_eq!(Mapping::load(&p).unwrap(), m);
        let g = Mapping::generic_two_deck();
        assert!(g.binding_for("deck2.hotcue8").is_some());
    }
}
