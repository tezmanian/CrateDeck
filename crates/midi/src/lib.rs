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

use midir::{MidiInput, MidiInputConnection};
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

/// One control → target assignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    /// The control.
    pub key: MidiKey,
    /// Application target, e.g. `"deck1.play"`.
    pub target: String,
    /// Interpretation.
    pub mode: ControlMode,
}

/// A controller mapping.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    /// Display name.
    pub name: String,
    /// Bindings.
    #[serde(default)]
    pub bindings: Vec<Binding>,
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
        self.bindings.retain(|b| b.target != target && b.key != key);
        self.bindings.push(Binding {
            key,
            target: target.to_string(),
            mode,
        });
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

#[cfg(test)]
mod tests {
    use super::*;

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
