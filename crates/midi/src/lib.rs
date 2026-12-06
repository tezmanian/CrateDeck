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

pub mod compiled;
pub mod devices;
pub mod fourteen;
pub mod guide;
pub mod leds;
pub mod mixxx;
pub mod monitor;
pub mod palette;
pub mod raw;
pub mod shift;
pub mod takeover;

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

/// Layer of a binding or LED: normal, or while a Shift button is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Layer {
    /// Without Shift.
    #[default]
    Normal,
    /// While Shift is held.
    Shift,
}

fn yes() -> bool {
    true
}

fn is_true(v: &bool) -> bool {
    *v
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_normal(l: &Layer) -> bool {
    *l == Layer::Normal
}

/// One control → target assignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    /// The control.
    pub key: MidiKey,
    /// Application target, e.g. `"deck1.play"`, `"side1.play"` (follows
    /// the side switch A/C), `"shift"`.
    pub target: String,
    /// Interpretation.
    pub mode: ControlMode,
    /// Step coding of relative encoders (ignored for other modes).
    #[serde(default)]
    pub encoding: RelEncoding,
    /// Layer: `Shift` = only while Shift is held.
    #[serde(default, skip_serializing_if = "is_normal")]
    pub layer: Layer,
    /// Absolute controls only act once they reach the current value (after
    /// a side switch or a change in the software).
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub soft_takeover: bool,
    /// 14-bit control: the CC number of the low 7 bits (usually 32 + n);
    /// the value is taken when both halves arrived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cc_lsb: Option<u8>,
    /// The device handles this control itself (e.g. master volume of its
    /// built-in sound card): never acted on.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ignore: bool,
    /// Read the control the other way round (value 1−v, encoder steps −n).
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert: bool,
    /// Pad mode the device is in when it sends this control (`hotcue`,
    /// `loop`, `fx`, `sampler` …). With `follow_device_pad_mode` the
    /// display of the pad mode follows the pad that was pressed last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_mode: Option<String>,
}

impl Binding {
    /// A binding on the normal layer with the defaults.
    pub fn new(key: MidiKey, target: &str, mode: ControlMode) -> Self {
        Self {
            key,
            target: target.to_string(),
            mode,
            encoding: RelEncoding::default(),
            layer: Layer::Normal,
            soft_takeover: true,
            cc_lsb: None,
            ignore: false,
            invert: false,
            pad_mode: None,
        }
    }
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

/// How an LED shows its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OutputKind {
    /// `on` / `off` (as before).
    #[default]
    OnOff,
    /// A level 0..1 mapped onto `min..max` (VU meters).
    Value,
    /// A colour mapped onto the device palette (`colors`); `off` when unset.
    Color,
}

/// A message CrateDeck sends to the controller when a state changes.
/// `state` names what is shown (see `docs/mappings.md`), e.g. `"side1.play"`
/// – sent with `on` when true, `off` when false.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputBinding {
    /// State name.
    pub state: String,
    /// Note or CC on this channel (0..15 inside, 1..16 in files of format 2).
    pub key: MidiKey,
    /// Value when the state is true.
    #[serde(default = "default_on")]
    pub on: u8,
    /// Value when the state is false.
    #[serde(default)]
    pub off: u8,
    /// On/off, level or colour.
    #[serde(default, skip_serializing_if = "is_default_kind")]
    pub kind: OutputKind,
    /// Lowest value for `Value`.
    #[serde(default)]
    pub min: u8,
    /// Highest value for `Value`.
    #[serde(default = "default_on")]
    pub max: u8,
    /// Blink while the state is "pending" (e.g. paused on the cue point).
    #[serde(default, skip_serializing_if = "is_false")]
    pub blink: bool,
    /// Shown on this layer (a different LED meaning under Shift).
    #[serde(default, skip_serializing_if = "is_normal")]
    pub layer: Layer,
    /// Lighting the device has on its own (the base of the Starlight): only
    /// sent when the user chose "level", dark when "off", never when "device".
    #[serde(default, skip_serializing_if = "is_false")]
    pub base_light: bool,
}

fn is_default_kind(k: &OutputKind) -> bool {
    *k == OutputKind::OnOff
}

fn default_on() -> u8 {
    127
}

impl OutputBinding {
    /// An on/off LED on the normal layer.
    pub fn new(state: &str, key: MidiKey, on: u8, off: u8) -> Self {
        Self {
            state: state.to_string(),
            key,
            on,
            off,
            kind: OutputKind::OnOff,
            min: 0,
            max: 127,
            blink: false,
            layer: Layer::Normal,
            base_light: false,
        }
    }

    /// Raw MIDI bytes for a state value.
    pub fn message(&self, active: bool) -> [u8; 3] {
        self.raw(if active { self.on } else { self.off })
    }

    /// Raw MIDI bytes carrying `value`.
    pub fn raw(&self, value: u8) -> [u8; 3] {
        let ch = self.key.channel & 0x0F;
        let status = match self.key.kind {
            MidiKind::Cc => 0xB0,
            _ => 0x90,
        } | ch;
        [status, self.key.number & 0x7F, value & 0x7F]
    }

    /// A level 0..1 as the value to send (`Value` outputs).
    pub fn level(&self, v: f32) -> u8 {
        let (lo, hi) = (self.min as f32, self.max as f32);
        (lo + (hi - lo) * v.clamp(0.0, 1.0)).round() as u8
    }
}

/// A controller mapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    /// File format: 2 = channels count 1..16 in the file (as in the makers'
    /// lists), older files (none) count inputs 0..15 and outputs 1..16.
    /// Inside the program channels are always 0..15.
    #[serde(default)]
    pub format: u32,
    /// Display name.
    pub name: String,
    /// Port name patterns of the device (part of the name, case does not
    /// matter); several because systems name ports differently.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<String>,
    /// Who made the mapping.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// Version of the mapping.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// Where the assignments come from (manual, recordings, …).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// The mapping was gone through with the real device. Without it the
    /// user is asked for feedback.
    #[serde(default, skip_serializing_if = "is_false")]
    pub verified: bool,
    /// Colour palette of the device for `Color` outputs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<palette::PaletteColor>,
    /// Built-in sound card: suggested audio setup (only applied after
    /// the user confirms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioHint>,
    /// Bindings.
    #[serde(default)]
    pub bindings: Vec<Binding>,
    /// Feedback to the controller (LEDs), e.g. which deck a side controls.
    #[serde(default)]
    pub outputs: Vec<OutputBinding>,
    /// Jog wheel resolution and scratch sensitivity.
    #[serde(default)]
    pub jog: JogSettings,
    /// The device has its own pad modes (it sends other notes per mode): the
    /// pad mode on screen follows the pad pressed last.
    #[serde(default, skip_serializing_if = "is_false")]
    pub follow_device_pad_mode: bool,
    /// Sent when the controller is connected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_connect: Vec<raw::RawMessage>,
    /// Sent when the controller is let go (quitting, switching mapping).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_disconnect: Vec<raw::RawMessage>,
    /// Sent at intervals while connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<raw::KeepAlive>,
    /// Imported Mixxx mapping: name of its `*.midi.xml` next to this file;
    /// its scripts run on their own thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mixxx_xml: Option<String>,
    /// Folder the mapping was loaded from (not saved).
    #[serde(skip)]
    pub base_dir: Option<std::path::PathBuf>,
    /// Controls to learn one after the other with the real device (see
    /// [`guide`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guide: Vec<guide::GuideStep>,
}

impl Default for Mapping {
    fn default() -> Self {
        Self {
            format: 2,
            name: String::new(),
            devices: Vec::new(),
            author: String::new(),
            version: String::new(),
            source: String::new(),
            verified: false,
            colors: Vec::new(),
            audio: None,
            bindings: Vec::new(),
            outputs: Vec::new(),
            jog: JogSettings::default(),
            follow_device_pad_mode: false,
            on_connect: Vec::new(),
            on_disconnect: Vec::new(),
            keep_alive: None,
            mixxx_xml: None,
            base_dir: None,
            guide: Vec::new(),
        }
    }
}

/// Audio setup a controller with a built-in sound card suggests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioHint {
    /// Part of the audio device name.
    pub device: String,
    /// Master output channels (1-based, e.g. `[1, 2]`).
    pub master: [u16; 2],
    /// Headphone output channels (1-based, e.g. `[3, 4]`).
    pub headphones: [u16; 2],
    /// The channels were checked with the device.
    #[serde(default)]
    pub verified: bool,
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
        let mut b = Binding::new(key, target, mode);
        b.encoding = encoding;
        self.bindings.push(b);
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
        Self::parse(&text)
    }

    /// Parse TOML text (format 1 or 2); channels are 0..15 afterwards.
    pub fn parse(text: &str) -> Result<Self, MappingError> {
        let mut m: Mapping = toml::from_str(text)?;
        if m.format >= 2 {
            for b in &mut m.bindings {
                b.key.channel = b.key.channel.saturating_sub(1);
            }
        }
        // Outputs counted 1..16 in format 1 and in format 2.
        for o in &mut m.outputs {
            o.key.channel = o.key.channel.saturating_sub(1);
        }
        m.format = 2;
        Ok(m)
    }

    /// TOML text in format 2 (channels 1..16 as in the makers' lists).
    pub fn to_toml(&self) -> Result<String, MappingError> {
        let mut m = self.clone();
        for b in &mut m.bindings {
            b.key.channel = (b.key.channel & 0x0F) + 1;
        }
        for o in &mut m.outputs {
            o.key.channel = (o.key.channel & 0x0F) + 1;
        }
        m.format = 2;
        Ok(toml::to_string_pretty(&m)?)
    }

    /// Does a port name belong to this mapping's device?
    pub fn matches_port(&self, port: &str) -> bool {
        devices::matches(&self.devices, port)
    }

    /// Save as TOML.
    pub fn save(&self, path: &Path) -> Result<(), MappingError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_toml()?)?;
        Ok(())
    }

    /// A starting point for typical two-deck controllers that send notes on
    /// channel 1 (deck A) and 2 (deck B) and CCs for the mixer. Real devices
    /// differ, so this is meant to be adjusted with MIDI learn.
    pub fn generic_two_deck() -> Self {
        let mut m = Mapping {
            name: "Generic 2-Deck".into(),
            ..Default::default()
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

/// Names of the available MIDI output ports.
pub fn list_outputs() -> Vec<String> {
    let Ok(out) = MidiOutput::new("CrateDeck-scan") else {
        return Vec::new();
    };
    out.ports()
        .iter()
        .filter_map(|p| out.port_name(p).ok())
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

/// Like [`connect`], but the callback also gets the raw bytes (for the
/// MIDI monitor); messages that are not notes, CCs or pitch bend come with
/// `None`.
pub fn connect_raw<F>(name: &str, mut on_message: F) -> Result<InputConnection, String>
where
    F: FnMut(&[u8], Option<MidiEvent>) + Send + 'static,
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
            move |_ts, bytes, _| on_message(bytes, parse(bytes)),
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
        let m = Mapping::parse(old).unwrap();
        assert_eq!(m.bindings.len(), 1);
        assert!(m.outputs.is_empty());
        // New fields take their defaults.
        let b = &m.bindings[0];
        assert_eq!(b.layer, Layer::Normal);
        assert!(b.soft_takeover && !b.ignore && b.cc_lsb.is_none());
        assert!(m.devices.is_empty() && m.colors.is_empty() && m.audio.is_none());
        // Saved again, the old fields come back unchanged (no noise).
        let again = m.to_toml().unwrap();
        assert!(!again.contains("layer") && !again.contains("soft_takeover"));
        assert_eq!(Mapping::parse(&again).unwrap(), m);
        let o = OutputBinding::new(
            "side1.deck3",
            MidiKey {
                kind: MidiKind::Note,
                channel: 1,
                number: 0x40,
            },
            127,
            0,
        );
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

    #[test]
    fn format_one_and_two_files_give_the_same_mapping() {
        // Format 1: inputs counted from 0, outputs from 1.
        let v1 = r#"
name = "T"
[[bindings]]
target = "side1.play"
mode = "Button"
[bindings.key]
kind = "Note"
channel = 1
number = 7
[[outputs]]
state = "side1.play"
[outputs.key]
kind = "Note"
channel = 2
number = 7
"#;
        // Format 2: everything counted from 1, as in the makers' lists.
        let v2 = v1
            .replace("name = \"T\"", "format = 2\nname = \"T\"")
            .replace(
                "channel = 1\nnumber = 7\n[[outputs]]",
                "channel = 2\nnumber = 7\n[[outputs]]",
            );
        let (a, b) = (Mapping::parse(v1).unwrap(), Mapping::parse(&v2).unwrap());
        assert_eq!(a, b);
        assert_eq!(a.bindings[0].key.channel, 1, "inside: 0..15");
        assert_eq!(a.outputs[0].key.channel, 1);
        // The input 0x91 and the LED message 0x91 are the same channel.
        assert_eq!(a.outputs[0].message(true)[0], 0x91);
        // Saved files are format 2 and read back unchanged.
        let text = a.to_toml().unwrap();
        assert!(text.contains("format = 2"));
        assert_eq!(Mapping::parse(&text).unwrap(), a);
    }

    #[test]
    fn device_pad_modes_raw_messages_and_base_light_roundtrip() {
        let text = r#"
name = "T"
verified = true
follow_device_pad_mode = true

[[on_connect]]
data = "B0 7F 7F"
[[on_connect]]
data = "90 24 00"
light = ["Level", "Off"]
[[on_disconnect]]
data = "90 24 7F"
light = ["Level"]
[keep_alive]
data = "F0 00 40 05 F7"
every_secs = 2.5

[[bindings]]
target = "side1.pad_1"
mode = "Button"
pad_mode = "loop"
[bindings.key]
kind = "Note"
channel = 6
number = 16

[[outputs]]
state = "side1.vu"
kind = "Value"
base_light = true
[outputs.key]
kind = "Note"
channel = 2
number = 35
"#;
        let m = Mapping::parse(text).unwrap();
        assert!(m.verified && m.follow_device_pad_mode);
        assert_eq!(m.bindings[0].pad_mode.as_deref(), Some("loop"));
        assert!(m.outputs[0].base_light);
        assert!(m.on_connect[0].applies(raw::BaseLight::Device));
        assert!(!m.on_connect[1].applies(raw::BaseLight::Device));
        assert_eq!(m.keep_alive.as_ref().unwrap().bytes().unwrap().len(), 5);
        // Saved and read again: nothing is lost.
        let p = std::env::temp_dir()
            .join("cratedeck_midi_test")
            .join("device.toml");
        m.save(&p).unwrap();
        assert_eq!(Mapping::load(&p).unwrap(), m);
        // Older files without any of it load as before.
        let old = Mapping::parse("name = \"Old\"").unwrap();
        assert!(!old.verified && !old.follow_device_pad_mode && old.on_connect.is_empty());
    }
}
