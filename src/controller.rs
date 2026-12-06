//! Controllers: finding the device and its mapping, connecting (and again
//! after re-plugging), the MIDI thread (parsed targets, Shift, soft
//! takeover), LED feedback and the audio setup a controller suggests.
//!
//! Mapping search order for a port: own mappings in the user folder
//! (`<config>/midi/devices/*.toml`), then the mappings that come with
//! CrateDeck (`mappings/`), then the MIDI-learn mapping (`midi/mapping.toml`).

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use midi::compiled::{Hit, Router};
use midi::{ControlMode, Layer, Mapping, OutputKind};

use crate::app::{CrateDeckApp, MidiUi};
use crate::config;
use crate::control::Ctl;
use crate::midi_targets::{parse, Target};
use crate::shortcuts::{Action, DeckAction};
use crate::ui::deck::PadMode;

/// Mappings that come with CrateDeck (file name, text).
pub const BUNDLED: [(&str, &str); 2] = [
    (
        "hercules-djcontrol-starlight.toml",
        include_str!("../mappings/hercules-djcontrol-starlight.toml"),
    ),
    (
        "pioneer-ddj-flx4.toml",
        include_str!("../mappings/pioneer-ddj-flx4.toml"),
    ),
];

/// Where the active mapping comes from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Origin {
    /// MIDI learn (`midi/mapping.toml`).
    #[default]
    Learn,
    /// Own file in the user folder.
    User(PathBuf),
    /// Comes with CrateDeck (file name in `mappings/`).
    Bundled(String),
}

/// The mappings that come with CrateDeck, then the ones imported from
/// Mixxx (lowest priority: own mappings, bundled native ones, then these).
pub fn bundled() -> Vec<(String, Mapping)> {
    let mut v = bundled_native();
    v.extend(crate::ui::mixxx_ui::imported_mappings());
    v
}

/// Only the mappings built into CrateDeck.
pub fn bundled_native() -> Vec<(String, Mapping)> {
    BUNDLED
        .iter()
        .filter_map(|(f, text)| match Mapping::parse(text) {
            Ok(m) => Some((f.to_string(), m)),
            Err(e) => {
                tracing::error!("Mitgeliefertes Mapping {f}: {e}");
                None
            }
        })
        .collect()
}

/// Folder of own device mappings.
pub fn user_dir() -> PathBuf {
    config::config_dir().join("midi").join("devices")
}

/// Own device mappings.
pub fn user_mappings(dir: &Path) -> Vec<(PathBuf, Mapping)> {
    let mut v: Vec<(PathBuf, Mapping)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .filter_map(|p| Mapping::load(&p).ok().map(|m| (p, m)))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// The mapping for a port: own mappings first, then bundled ones.
pub fn choose(
    port: &str,
    user: &[(PathBuf, Mapping)],
    bundled: &[(String, Mapping)],
) -> Option<(Mapping, Origin)> {
    user.iter()
        .find(|(_, m)| m.matches_port(port))
        .map(|(p, m)| (m.clone(), Origin::User(p.clone())))
        .or_else(|| {
            bundled
                .iter()
                .find(|(_, m)| m.matches_port(port))
                .map(|(f, m)| (m.clone(), Origin::Bundled(f.clone())))
        })
}

/// Port lists from the background poll.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ports {
    /// MIDI inputs.
    pub inputs: Vec<String>,
    /// MIDI outputs.
    pub outputs: Vec<String>,
}

/// Ask the system for MIDI ports every 2 s (never on the GUI thread).
pub fn spawn_port_poll(ctx: egui::Context) -> Receiver<Ports> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let _ = std::thread::Builder::new()
        .name("cratedeck-midi-ports".into())
        .spawn(move || {
            let mut last = None;
            loop {
                let now = Ports {
                    inputs: midi::list_inputs(),
                    outputs: midi::list_outputs(),
                };
                if last.as_ref() != Some(&now) {
                    if tx.send(now.clone()).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                    last = Some(now);
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    rx
}

/// Run a target hit by a controller (MIDI thread).
fn execute(ctl: &Ctl, r: &mut Router<Target>, h: Hit, t: Target, ui: &Sender<MidiUi>) {
    let mode = r.entries[h.entry].binding.mode;
    let action = |a: Action| {
        if !ctl.perform(a, h.pressed) && h.pressed {
            let _ = ui.send(MidiUi::Action(a));
        }
    };
    match t {
        Target::None => {}
        Target::Action(a) => action(ctl.route_midi(a)),
        Target::Side(s, da) => action(Action::Deck(ctl.side_deck(s), da)),
        Target::Deck(rf, c) => {
            let d = rf.deck(ctl);
            if mode == ControlMode::Relative {
                ctl.apply_cont(d, c, 0.0, h.steps);
                return;
            }
            if let Some(cur) = ctl.cont_value(d, c) {
                if !r.takeover(h.entry, d, h.value, cur) {
                    return;
                }
            }
            ctl.apply_cont(d, c, h.value, h.steps);
        }
        Target::Global(g) => {
            if let Some(cur) = ctl.global_value(g) {
                if !r.takeover(h.entry, 0, h.value, cur) {
                    return;
                }
            }
            ctl.apply_global(g, h.value);
        }
        Target::Pad(s, k) => {
            // A device with pad modes of its own: the pad mode on screen is
            // the one the pad belongs to.
            if h.pressed && r.mapping.follow_device_pad_mode {
                let mode = r.entries[h.entry]
                    .binding
                    .pad_mode
                    .as_deref()
                    .and_then(crate::pads::mode_from_id);
                if let Some(mode) = mode {
                    let _ = ui.send(MidiUi::PadMode {
                        deck: ctl.side_deck(s),
                        mode,
                    });
                }
            }
            let _ = ui.send(MidiUi::Pad {
                deck: ctl.side_deck(s),
                pad: k,
                pressed: h.pressed,
                shift: h.layer == Layer::Shift,
            });
        }
        Target::PadMode(s, m) => {
            if h.pressed {
                let _ = ui.send(MidiUi::PadMode {
                    deck: ctl.side_deck(s),
                    mode: m,
                });
            }
        }
        Target::Load(s) => {
            if h.pressed {
                let _ = ui.send(MidiUi::Action(Action::Deck(
                    ctl.side_deck(s),
                    DeckAction::Load,
                )));
            }
        }
        Target::Browse => {
            if h.steps != 0 {
                let _ = ui.send(MidiUi::Browse(h.steps));
            }
        }
    }
}

/// What an LED shows (parsed once per mapping).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Led {
    /// Deck playing (blinks while paused with a track, if `blink`).
    Play(usize),
    /// On the cue point while paused (blinks while paused elsewhere).
    Cue(usize),
    /// Sync on.
    Sync(usize),
    /// Headphone cue on.
    Pfl(usize),
    /// Loop active.
    Loop(usize),
    /// Slip on.
    Slip(usize),
    /// Keylock on.
    Keylock(usize),
    /// Hot cue k set (in its colour).
    HotCue(usize, usize),
    /// Pad k as the pad mode shows it.
    Pad(usize, usize),
    /// Pad k as the given pad mode shows it (fixed, for devices with pad
    /// modes of their own: one LED per mode and pad).
    PadIn(usize, PadMode, usize),
    /// This pad mode is selected.
    PadMode(usize, PadMode),
    /// Level meter of the side's deck.
    Vu(usize),
    /// The left side controls deck C.
    DeckIsC,
    /// The right side controls deck D.
    DeckIsD,
    /// Sampler slot k loaded (lit while playing).
    Sampler(usize),
    /// Old side states `side1.deck1` / `side1.deck3` / …: (side, upper).
    Legacy(usize, bool),
}

/// Parse an LED state name (see `docs/mappings.md`).
pub fn parse_led(s: &str) -> Option<Led> {
    match s {
        "deck_is_c" => return Some(Led::DeckIsC),
        "deck_is_d" => return Some(Led::DeckIsD),
        "side1.deck1" => return Some(Led::Legacy(0, false)),
        "side1.deck3" => return Some(Led::Legacy(0, true)),
        "side2.deck2" => return Some(Led::Legacy(1, false)),
        "side2.deck4" => return Some(Led::Legacy(1, true)),
        _ => {}
    }
    if let Some(k) = s.strip_prefix("sampler_") {
        let k: usize = k.parse().ok()?;
        return (1..=16).contains(&k).then_some(Led::Sampler(k - 1));
    }
    let (head, rest) = s.split_once('.')?;
    let side = match head {
        "side1" => 0,
        "side2" => 1,
        _ => return None,
    };
    if let Some(k) = rest.strip_prefix("hotcue_") {
        let k: usize = k.parse().ok()?;
        return (1..=8).contains(&k).then_some(Led::HotCue(side, k - 1));
    }
    if let Some(k) = rest.strip_prefix("pad_mode.") {
        return crate::pads::mode_from_id(k).map(|m| Led::PadMode(side, m));
    }
    if let Some(k) = rest.strip_prefix("pad_") {
        // `pad_loop_2`: pad 2 of the loop mode, whatever mode is shown.
        if let Some((mode, k)) = k.split_once('_') {
            let (mode, k) = (crate::pads::mode_from_id(mode)?, k.parse::<usize>().ok()?);
            return (1..=8)
                .contains(&k)
                .then_some(Led::PadIn(side, mode, k - 1));
        }
        let k: usize = k.parse().ok()?;
        return (1..=8).contains(&k).then_some(Led::Pad(side, k - 1));
    }
    Some(match rest {
        "play" => Led::Play(side),
        "cue" => Led::Cue(side),
        "sync" => Led::Sync(side),
        "pfl" => Led::Pfl(side),
        "loop_active" => Led::Loop(side),
        "slip" => Led::Slip(side),
        "keylock" => Led::Keylock(side),
        "vu" => Led::Vu(side),
        _ => return None,
    })
}

/// State of one LED right now: lit, waiting (blinks if allowed), colour,
/// level.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LedNow {
    /// Lit.
    pub on: bool,
    /// Waiting (paused on/away from the cue …): blinks when `blink`.
    pub pending: bool,
    /// Colour 0xRRGGBB for `Color` outputs.
    pub color: Option<u32>,
    /// Level 0..1 for `Value` outputs.
    pub level: f32,
}

/// The value to send for an output, given its state.
pub fn led_value(
    o: &midi::OutputBinding,
    now: LedNow,
    palette: &midi::palette::Palette,
    blink_on: bool,
) -> u8 {
    match o.kind {
        OutputKind::Value => o.level(now.level),
        OutputKind::Color if now.on => now.color.and_then(|c| palette.nearest(c)).unwrap_or(o.on),
        OutputKind::Color | OutputKind::OnOff => {
            if now.on || (o.blink && now.pending && blink_on) {
                o.on
            } else {
                o.off
            }
        }
    }
}

/// LED runtime of the connected controller.
#[derive(Default)]
pub struct LedRuntime {
    /// Mapping generation the cache belongs to.
    pub generation: u64,
    /// Outputs with their parsed state; `None` = unknown state.
    pub outputs: Vec<(midi::OutputBinding, Option<Led>)>,
    /// Palette of the device.
    pub palette: midi::palette::Palette,
    /// What was sent.
    pub sender: midi::leds::LedSender,
}

impl CrateDeckApp {
    /// State of an LED now.
    fn led_now(&self, led: Led) -> LedNow {
        let sh = &self.engine.shared;
        let deck = |s: usize| self.ctl.side_deck(s);
        let rgb = |c: egui::Color32| ((c.r() as u32) << 16) | ((c.g() as u32) << 8) | c.b() as u32;
        let on = |b: bool| LedNow {
            on: b,
            ..Default::default()
        };
        match led {
            Led::Play(s) => {
                let d = deck(s);
                let playing = sh.deck_status[d].playing.get();
                LedNow {
                    on: playing,
                    pending: !playing && self.decks[d].loaded.is_some(),
                    ..Default::default()
                }
            }
            Led::Cue(s) => {
                let d = deck(s);
                let st = &sh.deck_status[d];
                let loaded = self.decks[d].loaded.is_some();
                let at_cue = (st.position.get() - st.cue_point.get()).abs() < 0.02;
                let paused = !st.playing.get() && loaded;
                LedNow {
                    on: paused && at_cue,
                    pending: paused && !at_cue,
                    ..Default::default()
                }
            }
            Led::Sync(s) => on(sh.deck_status[deck(s)].sync.get()),
            Led::Pfl(s) => on(sh.decks[deck(s)].pfl.get()),
            Led::Loop(s) => on(sh.deck_status[deck(s)].loop_active.get()),
            Led::Slip(s) => on(sh.decks[deck(s)].slip.get()),
            Led::Keylock(s) => on(sh.decks[deck(s)].keylock.get()),
            Led::HotCue(s, k) => {
                let d = deck(s);
                LedNow {
                    on: sh.deck_status[d].hot_cues[k].get() >= 0.0,
                    color: Some(rgb(self.hot_colors[d][k])),
                    ..Default::default()
                }
            }
            Led::Pad(s, k) => self.pad_led(deck(s), self.decks[deck(s)].pad_mode, k),
            Led::PadIn(s, m, k) => self.pad_led(deck(s), m, k),
            Led::PadMode(s, m) => on(self.decks[deck(s)].pad_mode == m),
            Led::Vu(s) => {
                let st = &sh.deck_status[deck(s)];
                LedNow {
                    on: true,
                    level: st.peak[0].get().max(st.peak[1].get()).clamp(0.0, 1.0),
                    ..Default::default()
                }
            }
            Led::DeckIsC => on(self.ctl.state.four_decks.get() && self.ctl.state.layer[0].get()),
            Led::DeckIsD => on(self.ctl.state.four_decks.get() && self.ctl.state.layer[1].get()),
            Led::Sampler(k) => {
                let ss = &sh.sampler_status.slots[k];
                LedNow {
                    on: ss.playing.get(),
                    pending: ss.loaded.get(),
                    color: Some(self.sampler.bank.slots[k].color),
                    ..Default::default()
                }
            }
            Led::Legacy(s, upper) => {
                let c = self.ctl.state.four_decks.get() && self.ctl.state.layer[s].get();
                on(c == upper)
            }
        }
    }

    /// Pad `k` of deck `d` as pad mode `mode` shows it.
    fn pad_led(&self, d: usize, mode: PadMode, k: usize) -> LedNow {
        let sh = &self.engine.shared;
        let rgb = |c: egui::Color32| ((c.r() as u32) << 16) | ((c.g() as u32) << 8) | c.b() as u32;
        let on = |b: bool| LedNow {
            on: b,
            ..Default::default()
        };
        let st = &sh.deck_status[d];
        match mode {
            PadMode::HotCues => LedNow {
                on: st.hot_cues[k].get() >= 0.0,
                color: Some(rgb(self.hot_colors[d][k])),
                ..Default::default()
            },
            PadMode::Loop if k < 4 => LedNow {
                on: st.loop_active.get()
                    && (self.ctl.state.loop_beats[d].get() - crate::pads::LOOP_SIZES[k]).abs()
                        < 1e-6,
                color: Some(0x82E146),
                ..Default::default()
            },
            PadMode::Sampler => {
                let slot = self.sampler.page.min(1) * 8 + k;
                let ss = &sh.sampler_status.slots[slot];
                LedNow {
                    on: ss.loaded.get(),
                    pending: ss.waiting.get(),
                    color: Some(self.sampler.bank.slots[slot].color),
                    ..Default::default()
                }
            }
            PadMode::Fx => on(match k {
                0 => sh.decks[d].slip.get(),
                1 => st.reverse.get(),
                2 => st.censor.get(),
                3 | 4 => st.braking.get(),
                _ => false,
            }),
            PadMode::Stems if k < 4 => on(st.stems_ready.get() && sh.decks[d].stems[k].get() > 0.5),
            _ => LedNow::default(),
        }
    }

    /// Per frame: LEDs (only changes, ≤ 30 Hz per LED, common blink phase).
    pub fn update_midi_leds(&mut self) {
        // A script drives the LEDs of a Mixxx mapping itself.
        if self.midi.out.is_none() || self.midi.script.is_some() {
            return;
        }
        let generation = self.midi.generation.load(Ordering::Relaxed);
        if self.midi.leds.generation != generation || self.midi.leds.outputs.is_empty() {
            let m = self
                .midi
                .mapping
                .lock()
                .map(|m| m.clone())
                .unwrap_or_default();
            self.midi.leds.outputs = m
                .outputs
                .iter()
                .map(|o| (o.clone(), parse_led(&o.state)))
                .collect();
            self.midi.leds.palette = midi::palette::Palette::new(&m.colors);
            self.midi.leds.sender = midi::leds::LedSender::new(m.outputs.len());
            self.midi.leds.generation = generation;
        }
        let now_ms = self.midi.started.elapsed().as_millis() as u64;
        let blink = midi::leds::blink_on(now_ms);
        let shifted = [self.midi.shifted[0].get(), self.midi.shifted[1].get()];
        let outs = &self.midi.leds.outputs;
        // An LED with a Shift variant shows that one while Shift is held.
        let wanted: Vec<u8> = outs
            .iter()
            .enumerate()
            .map(|(i, (o, led))| {
                let side = match led {
                    Some(
                        Led::Play(s) | Led::Cue(s) | Led::Sync(s) | Led::Pfl(s) | Led::Loop(s),
                    ) => *s,
                    Some(
                        Led::Pad(s, _)
                        | Led::PadIn(s, _, _)
                        | Led::HotCue(s, _)
                        | Led::PadMode(s, _),
                    ) => *s,
                    _ => 0,
                };
                let sh = shifted[side] || shifted[1 - side] && o.layer == Layer::Shift;
                let other = outs
                    .iter()
                    .enumerate()
                    .find(|(j, (p, _))| *j != i && p.key == o.key && p.layer != o.layer);
                let (o, led) = match (o.layer, sh, other) {
                    (Layer::Normal, true, Some((_, (p, l)))) => (p, l),
                    (Layer::Shift, false, Some((_, (p, l)))) => (p, l),
                    _ => (o, led),
                };
                let now = led.map(|l| self.led_now(l)).unwrap_or_default();
                led_value(o, now, &self.midi.leds.palette, blink)
            })
            .collect();
        // The lighting the device has on its own (base): level, dark or
        // left to the device.
        let light = self.cfg.midi_base_light;
        let wanted: Vec<u8> = wanted
            .into_iter()
            .zip(&self.midi.leds.outputs)
            .map(|(v, (o, _))| match (o.base_light, light) {
                (true, midi::raw::BaseLight::Off) => o.off,
                _ => v,
            })
            .collect();
        let mut send = Vec::new();
        self.midi.leds.sender.update(now_ms, &wanted, &mut send);
        if let Some(out) = self.midi.out.as_mut() {
            for (i, v) in send {
                let o = &self.midi.leds.outputs[i].0;
                if o.base_light && light == midi::raw::BaseLight::Device {
                    continue;
                }
                out.send(&o.raw(v));
            }
        }
    }

    /// Send the raw messages of a list that apply to the base lighting.
    fn send_raw(&mut self, list: &[midi::raw::RawMessage]) {
        let light = self.cfg.midi_base_light;
        if let Some(out) = self.midi.out.as_mut() {
            for m in list.iter().filter(|m| m.applies(light)) {
                match m.bytes() {
                    Some(b) => out.send(&b),
                    None => tracing::warn!("MIDI-Mapping: ungültige Nachricht {:?}", m.data),
                }
            }
        }
    }

    /// The mapping of the connected controller (a copy).
    fn mapping_copy(&self) -> midi::Mapping {
        self.midi
            .mapping
            .lock()
            .map(|m| m.clone())
            .unwrap_or_default()
    }

    /// Controller connected: send the start messages (ask for all control
    /// values, switch off the device's light show …).
    fn midi_on_connect(&mut self) {
        let m = self.mapping_copy();
        self.midi.light_sent = self.cfg.midi_base_light;
        self.send_raw(&m.on_connect);
        self.midi.keep_alive = m
            .keep_alive
            .as_ref()
            .and_then(|k| Some((k.bytes()?, Duration::from_secs_f64(k.every_secs.max(0.2)))));
        self.midi.keep_alive_at = Instant::now();
    }

    /// Controller let go: the closing messages (light show on again …).
    fn midi_on_disconnect(&mut self) {
        let m = self.mapping_copy();
        self.send_raw(&m.on_disconnect);
        self.midi.keep_alive = None;
    }

    /// Per frame: keep-alive messages, and a changed base lighting setting.
    fn midi_housekeeping(&mut self) {
        if self.midi.out.is_none() {
            return;
        }
        if let Some((bytes, every)) = self.midi.keep_alive.clone() {
            if self.midi.keep_alive_at.elapsed() >= every {
                self.midi.keep_alive_at = Instant::now();
                if let Some(out) = self.midi.out.as_mut() {
                    out.send(&bytes);
                }
            }
        }
        let light = self.cfg.midi_base_light;
        if light != self.midi.light_sent {
            // Undo what the old choice did, then apply the new one.
            let m = self.mapping_copy();
            let old = self.midi.light_sent;
            self.midi.light_sent = light;
            if let Some(out) = self.midi.out.as_mut() {
                for msg in m.on_disconnect.iter().filter(|x| !x.light.is_empty()) {
                    if msg.applies(old) && !msg.applies(light) {
                        continue;
                    }
                    if let Some(b) = msg.bytes() {
                        out.send(&b);
                    }
                }
            }
            let apply: Vec<_> = m
                .on_connect
                .iter()
                .filter(|x| !x.light.is_empty())
                .cloned()
                .collect();
            self.send_raw(&apply);
            self.midi.leds.sender.reset();
        }
    }

    /// LEDs off (when quitting or disconnecting), then the closing messages
    /// of the mapping.
    pub fn midi_leds_off(&mut self) {
        let m = self.mapping_copy();
        if let Some(out) = self.midi.out.as_mut() {
            for o in &m.outputs {
                out.send(&o.raw(o.off));
            }
        }
        self.midi_on_disconnect();
    }

    /// Connect the input `name`: with the mapping found for it (own, then
    /// bundled), else the MIDI-learn mapping.
    pub fn connect_midi(&mut self, name: &str, ctx: &egui::Context) {
        self.midi_leds_off();
        self.stop_script();
        self.midi.conn = None;
        self.midi.out = None;
        let found = choose(name, &user_mappings(&user_dir()), &bundled());
        let recognised = found.is_some();
        let (mapping, origin) = found.unwrap_or_else(|| {
            let m = Mapping::load(&learn_path()).unwrap_or_else(|_| Mapping::generic_two_deck());
            (m, Origin::Learn)
        });
        let audio = mapping.audio.clone();
        let has_bindings = !mapping.bindings.is_empty();
        // A Mixxx mapping with scripts: its own thread, fed with every message.
        let script_tx = self.start_script(&mapping);
        let has_guide = !mapping.guide.is_empty();
        let dev_name = mapping.name.clone();
        self.set_mapping(mapping, origin);
        let ctl = self.ctl.clone();
        let ui_tx = self.midi.ui_tx.clone();
        let ctx2 = ctx.clone();
        let shared = self.midi.mapping.clone();
        let generation = self.midi.generation.clone();
        let learn = self.midi.learn.clone();
        let last = self.midi.last.clone();
        let monitor = self.midi.monitor.clone();
        let guide = self.midi.guide_events.clone();
        let shifted = self.midi.shifted.clone();
        let started = self.midi.started;
        let mut router: Option<(u64, Router<Target>)> = None;
        let mut hits: Vec<(Hit, Target)> = Vec::with_capacity(16);
        let mut sides = [usize::MAX; 2];
        let result = midi::connect_raw(name, move |raw, ev| {
            if let Some(tx) = &script_tx {
                let _ = tx.try_send(mixxx_script::bridge::Msg::Midi(raw.to_vec()));
            }
            let t_ms = started.elapsed().as_millis() as u64;
            let Some(ev) = ev else {
                if let Ok(mut m) = monitor.lock() {
                    m.push(t_ms, raw, midi::compiled::Outcome::Unbound);
                }
                return;
            };
            // Guided learning takes every message.
            if let Ok(g) = guide.lock() {
                if let Some(tx) = g.as_ref() {
                    let _ = tx.send(ev);
                    ctx2.request_repaint();
                    return;
                }
            }
            if let Ok(mut l) = learn.lock() {
                if let Some((target, mode)) = l.take() {
                    if let Ok(mut m) = shared.lock() {
                        m.learn(ev.key, &target, mode);
                    }
                    generation.fetch_add(1, Ordering::Relaxed);
                    let _ = ui_tx.send(MidiUi::Learned(target, ev.key));
                    ctx2.request_repaint();
                    return;
                }
            }
            if let Ok(mut l) = last.lock() {
                *l = Some(ev.key.to_string());
            }
            // The mapping changed (learn, other mapping): prepare it again.
            let g = generation.load(Ordering::Relaxed);
            if router.as_ref().map(|r| r.0) != Some(g) {
                let m = shared.lock().map(|m| m.clone()).unwrap_or_default();
                router = Some((g, Router::new(m, parse)));
            }
            let Some((_, r)) = router.as_mut() else {
                return;
            };
            ctl.state
                .jog_secs_per_tick
                .set(r.mapping.jog.secs_per_tick());
            let now_sides = [ctl.side_deck(0), ctl.side_deck(1)];
            if now_sides != sides {
                r.reset_takeover();
                sides = now_sides;
            }
            hits.clear();
            let outcome = r.handle(&ev, |e, h| hits.push((h, e.target)));
            shifted[0].set(r.shifted(Some(0)));
            shifted[1].set(r.shifted(Some(1)));
            for (h, t) in hits.drain(..) {
                execute(&ctl, r, h, t, &ui_tx);
            }
            if let Ok(mut m) = monitor.lock() {
                m.push(t_ms, raw, outcome);
            }
            ctx2.request_repaint();
        });
        match result {
            Ok(c) => {
                self.midi.conn = Some(c);
                let out = midi::devices::find_output(name, &midi::list_outputs());
                self.midi.out = out.and_then(|o| midi::connect_output(&o).ok());
                self.midi_on_connect();
                self.midi.leds.sender.reset();
                self.midi.leds.outputs.clear();
                self.midi.failed = None;
                self.cfg.midi_device = Some(name.to_string());
                let msg = match (recognised, has_bindings, has_guide) {
                    (true, true, _) => tf!(
                        "{dev_name} erkannt – Mapping geladen",
                        "{dev_name} detected – mapping loaded"
                    ),
                    (true, false, true) => tf!(
                        "{dev_name} erkannt – Einstellungen → MIDI → „Geführt anlernen“ richtet ihn einmalig ein",
                        "{dev_name} detected – Settings → MIDI → “Guided learning” sets it up once"
                    ),
                    _ => tf!(
                        "MIDI-Controller verbunden: {name}",
                        "MIDI controller connected: {name}"
                    ),
                };
                self.set_status(msg, false);
                if let Some(a) = audio.filter(|_| recognised) {
                    let matches = self.cfg.audio.device.as_deref().is_some_and(|d| {
                        midi::devices::matches(std::slice::from_ref(&a.device), d)
                    });
                    if !matches && !self.cfg.audio_offer_declined.contains(&a.device) {
                        self.midi.audio_offer = Some(a);
                    }
                }
            }
            Err(e) => {
                self.midi.failed = Some(name.to_string());
                self.set_status(format!("MIDI: {e}"), true);
            }
        }
    }

    /// Use `mapping` (shared with the MIDI thread, which prepares it anew).
    pub fn set_mapping(&mut self, mapping: Mapping, origin: Origin) {
        if let Ok(mut m) = self.midi.mapping.lock() {
            *m = mapping;
        }
        self.midi.origin = origin;
        self.midi.generation.fetch_add(1, Ordering::Relaxed);
    }

    /// The mapping was edited in place: the MIDI thread prepares it anew.
    pub fn mapping_changed(&self) {
        self.midi.generation.fetch_add(1, Ordering::Relaxed);
    }

    /// Disconnect the controller (LEDs off first).
    pub fn disconnect_midi(&mut self) {
        self.midi_leds_off();
        self.stop_script();
        self.midi.conn = None;
        self.midi.out = None;
    }

    /// Start the script thread of a Mixxx mapping (if it has scripts);
    /// returns the channel the MIDI thread feeds it through.
    fn start_script(
        &mut self,
        mapping: &Mapping,
    ) -> Option<crossbeam_channel::Sender<mixxx_script::bridge::Msg>> {
        let (xml_name, dir) = (mapping.mixxx_xml.clone()?, mapping.base_dir.clone()?);
        let xml = std::fs::read_to_string(dir.join(&xml_name)).ok()?;
        let (out_tx, out_rx) = crossbeam_channel::bounded::<Vec<u8>>(4096);
        let (ctl, ui) = (self.ctl.clone(), self.midi.ui_tx.clone());
        let handle = mixxx_script::bridge::spawn(xml, dir, move || {
            crate::mixxx_host::AppBackend::new(ctl, ui, out_tx)
        });
        let tx = handle.tx.clone();
        self.midi.script = Some(handle);
        self.midi.script_rx = Some(out_rx);
        self.midi.script_error = None;
        Some(tx)
    }

    /// Stop the script thread: `shutdown()` runs, its last messages go out.
    pub fn stop_script(&mut self) {
        if let Some(h) = self.midi.script.take() {
            h.stop();
        }
        self.drain_script_output();
        self.midi.script_rx = None;
    }

    /// Messages of the script to the controller (LEDs, SysEx).
    fn drain_script_output(&mut self) {
        let Some(rx) = &self.midi.script_rx else {
            return;
        };
        for _ in 0..512 {
            let Ok(b) = rx.try_recv() else { break };
            if let Some(out) = self.midi.out.as_mut() {
                out.send(&b);
            }
        }
    }

    /// Per frame: the script's output and its state (stopped after errors).
    fn script_tick(&mut self) {
        self.drain_script_output();
        let st = self.midi.script.as_ref().map(|h| h.status());
        if let Some(e) = st.and_then(|s| s.error) {
            if self.midi.script_error.as_deref() != Some(&e) {
                self.midi.script_error = Some(e.clone());
                self.set_status(
                    tf!(
                        "Mixxx-Skript angehalten: {e} – die übrigen Zuordnungen laufen weiter",
                        "Mixxx script stopped: {e} – the other controls keep working"
                    ),
                    true,
                );
            }
        }
    }

    /// Per frame: port changes (unplugged, plugged in), LEDs.
    pub fn controller_tick(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.midi.ports_rx {
            if let Ok(p) = rx.try_recv() {
                self.midi.ports = p;
                self.settings.midi_ports = self.midi.ports.inputs.clone();
                self.on_ports_changed(ctx);
            }
        }
        self.midi_housekeeping();
        self.script_tick();
        self.update_midi_leds();
    }

    fn on_ports_changed(&mut self, ctx: &egui::Context) {
        let inputs = self.midi.ports.inputs.clone();
        // Unplugged: let go without blocking; reconnected when it is back.
        if let Some(name) = self.midi.conn.as_ref().map(|c| c.name.clone()) {
            if !inputs.contains(&name) {
                self.stop_script();
                self.midi.conn = None;
                self.midi.out = None;
                self.set_status(
                    tf!(
                        "Controller getrennt: {name} – wird beim Einstecken wieder verbunden",
                        "Controller disconnected: {name} – reconnects when plugged in"
                    ),
                    true,
                );
            }
            return;
        }
        if let Some(f) = &self.midi.failed {
            if !inputs.contains(f) {
                self.midi.failed = None;
            }
        }
        // The chosen controller, else a device a mapping knows.
        let user = user_mappings(&user_dir());
        let bundled = bundled();
        let pick = self
            .cfg
            .midi_device
            .clone()
            .filter(|d| inputs.contains(d))
            .or_else(|| {
                inputs
                    .iter()
                    .find(|p| choose(p, &user, &bundled).is_some())
                    .cloned()
            })
            .filter(|p| self.midi.failed.as_ref() != Some(p));
        if let Some(p) = pick {
            self.connect_midi(&p, ctx);
        }
    }

    /// Save the active mapping where it belongs: the MIDI-learn file, the
    /// own file, or – for a bundled mapping – a new own copy.
    pub fn save_mapping(&mut self) {
        let path = match &self.midi.origin {
            Origin::Learn => learn_path(),
            Origin::User(p) => p.clone(),
            Origin::Bundled(f) => user_dir().join(f),
        };
        let r = self
            .midi
            .mapping
            .lock()
            .map_err(|e| e.to_string())
            .and_then(|m| m.save(&path).map_err(|e| e.to_string()));
        match r {
            Ok(()) => {
                if matches!(self.midi.origin, Origin::Bundled(_)) {
                    self.midi.origin = Origin::User(path.clone());
                }
                self.set_status(
                    tf!(
                        "MIDI-Mapping gespeichert: {}",
                        "MIDI mapping saved: {}",
                        path.display()
                    ),
                    false,
                );
            }
            Err(e) => self.set_status(format!("MIDI-Mapping: {e}"), true),
        }
    }

    /// "Edit as own copy": the bundled mapping is saved into the user
    /// folder and used from there (it then has priority).
    pub fn copy_mapping_to_user(&mut self) {
        if let Origin::Bundled(_) = self.midi.origin {
            self.save_mapping();
        }
    }

    /// Set the audio device as the controller suggests (after the user
    /// confirmed): master and headphone channels of its sound card.
    pub fn apply_audio_hint(&mut self, hint: &midi::AudioHint, ctx: &egui::Context) {
        let devices = core_audio::output::list_devices(self.cfg.audio.host.as_deref());
        let Some(dev) = devices
            .iter()
            .find(|d| midi::devices::matches(std::slice::from_ref(&hint.device), &d.name))
        else {
            self.set_status(
                tf!(
                    "Audio-Gerät „{}“ nicht gefunden",
                    "Audio device “{}” not found",
                    hint.device
                ),
                true,
            );
            return;
        };
        let need = hint.master[1].max(hint.headphones[1]);
        if dev.max_channels < need {
            self.set_status(
                tf!(
                    "„{}“ hat nur {} Ausgänge – Kopfhörer bitte in Einstellungen → Audio wählen",
                    "“{}” has only {} outputs – please choose the headphones in Settings → Audio",
                    dev.name,
                    dev.max_channels
                ),
                true,
            );
            return;
        }
        self.cfg.audio.device = Some(dev.name.clone());
        self.cfg.audio.master_channel = hint.master[0].saturating_sub(1) as u32;
        self.cfg.audio.cue_channel = Some(hint.headphones[0].saturating_sub(1) as u32);
        self.cfg.audio.cue_split = false;
        self.settings.audio = None;
        self.reconnect_audio(ctx);
        self.cfg.save();
    }
}

/// The MIDI-learn mapping file.
pub fn learn_path() -> PathBuf {
    config::config_dir().join("midi").join("mapping.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything a mapping file promises must be something the app knows:
    /// targets, LED states, raw messages, pad modes; no control twice.
    fn check_mapping(file: &str, m: &Mapping) {
        let mut seen = std::collections::HashSet::new();
        for b in &m.bindings {
            assert!(
                b.ignore || parse(&b.target).is_some(),
                "{file}: target {}",
                b.target
            );
            assert!(
                seen.insert((b.key, b.layer, b.pad_mode.clone())),
                "{file}: {} twice",
                b.key
            );
            assert!(b.key.channel < 16, "{file}: channel of {}", b.target);
            if let Some(p) = &b.pad_mode {
                assert!(
                    crate::pads::mode_from_id(p).is_some(),
                    "{file}: pad mode {p}"
                );
            }
        }
        let mut leds = std::collections::HashSet::new();
        for o in &m.outputs {
            assert!(
                parse_led(&o.state).is_some(),
                "{file}: LED state {}",
                o.state
            );
            assert!(
                (0..16).contains(&o.key.channel),
                "{file}: LED channel of {}",
                o.state
            );
            assert!(leds.insert((o.key, o.layer)), "{file}: LED {} twice", o.key);
        }
        for s in &m.guide {
            assert!(
                parse(&s.target).is_some(),
                "{file}: guide target {}",
                s.target
            );
            if let Some(l) = &s.led {
                assert!(parse_led(l).is_some(), "{file}: LED state {l}");
            }
        }
        for r in m.on_connect.iter().chain(&m.on_disconnect) {
            assert!(r.bytes().is_some(), "{file}: message {:?}", r.data);
        }
        if let Some(k) = &m.keep_alive {
            assert!(
                k.bytes().is_some() && k.every_secs > 0.0,
                "{file}: keep alive"
            );
        }
    }

    #[test]
    fn bundled_mappings_parse_and_own_ones_win() {
        let b = bundled_native();
        assert_eq!(b.len(), BUNDLED.len(), "every bundled mapping parses");
        let star = &b[0].1;
        assert!(star.matches_port("DJControl Starlight:DJControl Starlight MIDI 1 20:0"));
        for (file, m) in &b {
            check_mapping(file, m);
        }
        assert!(!star.bindings.is_empty() && !star.outputs.is_empty());
        assert!(star.follow_device_pad_mode);
        assert!(!star.verified, "not gone through on the device yet");
        assert_eq!(star.jog.ticks_per_rev, 248.0);
        // An own mapping for the same device has priority.
        let own = Mapping {
            name: "Mine".into(),
            devices: vec!["starlight".into()],
            ..Default::default()
        };
        let user = vec![(PathBuf::from("/u/mine.toml"), own)];
        let (m, o) = choose("DJControl Starlight", &user, &b).unwrap();
        assert_eq!(m.name, "Mine");
        assert_eq!(o, Origin::User(PathBuf::from("/u/mine.toml")));
        let (m, o) = choose("DJControl Starlight", &[], &b).unwrap();
        assert_eq!(m.name, "Hercules DJControl Starlight");
        assert!(matches!(o, Origin::Bundled(_)));
        assert!(choose("Some Keyboard", &user, &b).is_none());
    }

    #[test]
    fn led_states_and_values() {
        assert_eq!(parse_led("side1.play"), Some(Led::Play(0)));
        assert_eq!(parse_led("side2.hotcue_3"), Some(Led::HotCue(1, 2)));
        assert_eq!(parse_led("side2.pad_4"), Some(Led::Pad(1, 3)));
        assert_eq!(
            parse_led("side1.pad_loop_2"),
            Some(Led::PadIn(0, PadMode::Loop, 1))
        );
        assert_eq!(parse_led("side1.pad_nonsense_2"), None);
        assert_eq!(
            parse_led("side1.pad_mode.loop"),
            Some(Led::PadMode(0, PadMode::Loop))
        );
        assert_eq!(parse_led("sampler_16"), Some(Led::Sampler(15)));
        assert_eq!(parse_led("deck_is_c"), Some(Led::DeckIsC));
        assert_eq!(parse_led("side1.deck3"), Some(Led::Legacy(0, true)));
        assert_eq!(parse_led("side3.play"), None);
        let key = midi::MidiKey {
            kind: midi::MidiKind::Note,
            channel: 2,
            number: 7,
        };
        let mut o = midi::OutputBinding::new("side1.play", key, 127, 0);
        let pal = midi::palette::Palette::default();
        let paused = LedNow {
            pending: true,
            ..Default::default()
        };
        assert_eq!(
            led_value(&o, paused, &pal, true),
            0,
            "no blink unless asked"
        );
        o.blink = true;
        assert_eq!(led_value(&o, paused, &pal, true), 127);
        assert_eq!(led_value(&o, paused, &pal, false), 0);
        o.kind = OutputKind::Value;
        o.min = 10;
        o.max = 110;
        let half = LedNow {
            level: 0.5,
            ..Default::default()
        };
        assert_eq!(led_value(&o, half, &pal, true), 60);
        o.kind = OutputKind::Color;
        let colours = vec![
            midi::palette::PaletteColor {
                rgb: "#ff0000".into(),
                value: 5,
            },
            midi::palette::PaletteColor {
                rgb: "#0000ff".into(),
                value: 9,
            },
        ];
        let pal = midi::palette::Palette::new(&colours);
        let cue = LedNow {
            on: true,
            color: Some(0x3A8DDE),
            ..Default::default()
        };
        assert_eq!(led_value(&o, cue, &pal, true), 9);
        assert_eq!(
            led_value(&o, LedNow::default(), &pal, true),
            0,
            "unset = off"
        );
    }

    /// Every line of the DDJ-FLX4 mapping is checked against the table typed
    /// over from the maker's list (`tests/data/ddj-flx4-reference.csv`): the
    /// numbers exist there, the target is the one named there, and no line of
    /// the table with a target is missing from the mapping.
    #[test]
    fn ddj_flx4_matches_the_reference_table() {
        use std::collections::HashMap;
        let m = Mapping::parse(include_str!("../mappings/pioneer-ddj-flx4.toml")).unwrap();
        assert!(m.matches_port("DDJ-FLX4 MIDI 1"));
        assert!(!m.verified, "not gone through on the device yet");
        assert!(m.follow_device_pad_mode);
        // (direction, channel 1..16, kind, number) -> (control, target)
        let mut table: HashMap<(String, u8, String, u8), (String, String)> = HashMap::new();
        for line in include_str!("../tests/data/ddj-flx4-reference.csv")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.starts_with("control,"))
        {
            let f: Vec<&str> = line.split(',').collect();
            assert_eq!(f.len(), 6, "{line}");
            let key = (
                f[1].to_string(),
                f[2].parse().unwrap(),
                f[3].to_string(),
                f[4].parse().unwrap(),
            );
            assert!(
                table
                    .insert(key, (f[0].to_string(), f[5].to_string()))
                    .is_none(),
                "twice in the table: {line}"
            );
        }
        let kind = |k: midi::MidiKind| format!("{k:?}");
        let mut used = std::collections::HashSet::new();
        for b in &m.bindings {
            let key = (
                "in".to_string(),
                b.key.channel + 1,
                kind(b.key.kind),
                b.key.number,
            );
            let (control, target) = table
                .get(&key)
                .unwrap_or_else(|| panic!("{} ({}) is not in the table", b.target, b.key));
            assert_eq!(&b.target, target, "{control}");
            used.insert(key);
            if let Some(l) = b.cc_lsb {
                // The low half of a 14-bit control is the MSB number + 32.
                assert_eq!(l, b.key.number + 32, "{control}");
            }
        }
        for o in &m.outputs {
            let key = (
                "out".to_string(),
                o.key.channel + 1,
                kind(o.key.kind),
                o.key.number,
            );
            let (control, target) = table
                .get(&key)
                .unwrap_or_else(|| panic!("LED {} ({}) is not in the table", o.state, o.key));
            assert_eq!(&o.state, target, "{control}");
            used.insert(key);
        }
        for (key, (control, _)) in &table {
            assert!(
                used.contains(key),
                "{control} {key:?} is not in the mapping"
            );
        }
        assert!(table.len() > 300, "{} lines", table.len());
        // Shift buttons, 14-bit pitch, jog as the list says (offset 0x40).
        let pitch = m.binding_for("side1.pitch").unwrap();
        assert_eq!((pitch.key.number, pitch.cc_lsb), (0, Some(32)));
        assert_eq!(
            m.binding_for("side2.jog").unwrap().encoding,
            midi::RelEncoding::Offset64
        );
        assert!(m.binding_for("mixer.master").unwrap().ignore);
    }

    /// Channels (0-based, sorted) the pad bindings of a side use.
    fn pad_channels(m: &Mapping, side: &str) -> Vec<u8> {
        let mut v: Vec<u8> = m
            .bindings
            .iter()
            .filter(|b| b.target.starts_with(&format!("{side}.pad_")) && b.pad_mode.is_some())
            .map(|b| b.key.channel)
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Structure of the pad channels, independent of any table: every deck
    /// has its own channels, no channel serves both decks, and with Shift the
    /// device uses the channel right after the normal one (FLX4).
    #[test]
    fn pad_channels_belong_to_one_deck_each() {
        let flx4 = Mapping::parse(include_str!("../mappings/pioneer-ddj-flx4.toml")).unwrap();
        let (a, b) = (pad_channels(&flx4, "side1"), pad_channels(&flx4, "side2"));
        // Deck 1: channel 8 and Shift 9; deck 2: channel 10 and Shift 11
        // (0-based 7/8 and 9/10).
        assert_eq!(a.len(), 2, "deck 1 pads on exactly two channels: {a:?}");
        assert_eq!(b.len(), 2, "deck 2 pads on exactly two channels: {b:?}");
        assert_eq!(a[1], a[0] + 1, "Shift directly after the normal channel");
        assert_eq!(b[1], b[0] + 1, "Shift directly after the normal channel");
        assert!(
            a.iter().all(|c| !b.contains(c)),
            "no channel for both decks"
        );
        assert_eq!((a[0], b[0]), (7, 9));
        // LEDs of the pads sit on the normal channels of their deck.
        for o in &flx4.outputs {
            let pad = o.state.contains(".pad_") && !o.state.contains("pad_mode");
            let cue = o.state.contains(".hotcue_");
            if pad || cue {
                let want = if o.state.starts_with("side1") {
                    a[0]
                } else {
                    b[0]
                };
                assert_eq!(o.key.channel, want, "LED {}", o.state);
            }
        }
        // Starlight: channel 7 only for deck A, channel 8 only for deck B
        // (0-based 6 and 7); Shift is a different note, not another channel.
        let star = Mapping::parse(include_str!(
            "../mappings/hercules-djcontrol-starlight.toml"
        ))
        .unwrap();
        assert_eq!(pad_channels(&star, "side1"), vec![6]);
        assert_eq!(pad_channels(&star, "side2"), vec![7]);
    }

    /// The messages of the Starlight reference (`tests/midi/starlight-reference.rec`)
    /// reach the expected targets, the pad modes of the device switch the
    /// pad display, and Shift on the device gives the Shift variants.
    #[test]
    fn starlight_reference_drives_the_mapping() {
        use crate::control::ControlState;
        let text = include_str!("../tests/midi/starlight-reference.rec");
        let m = Mapping::parse(include_str!(
            "../mappings/hercules-djcontrol-starlight.toml"
        ))
        .unwrap();
        assert!(m.matches_port("DJControl Starlight MIDI 1"));
        let engine = core_audio::Engine::start(&core_audio::AudioConfig::default(), true);
        let ctl = Ctl {
            engine: engine.controller(),
            state: std::sync::Arc::new(ControlState::default()),
        };
        let mut r: Router<Target> = Router::new(m, parse);
        let (tx, rx) = crossbeam_channel::unbounded();
        let (mut checked, mut expected_ui) = (0, Vec::new());
        for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
            let (data, want) = line.split_once('#').expect("expected target");
            let want = want.trim();
            let mut parts = data.split_whitespace();
            parts.next(); // time
            let bytes: Vec<u8> = parts.map(|p| u8::from_str_radix(p, 16).unwrap()).collect();
            let ev = midi::parse(&bytes).unwrap();
            let mut hits = Vec::new();
            let o = r.handle(&ev, |e, h| hits.push((h, e.target, e.binding.clone())));
            let name = hits
                .first()
                .map(|(_, _, b)| b.target.clone())
                .or_else(|| (o == midi::compiled::Outcome::Shift).then(|| "shift".to_string()))
                .unwrap_or_else(|| "-".into());
            // "side1.pad_1 hotcue shift": the target, then pad mode and Shift.
            let mut w = want.split_whitespace();
            assert_eq!(name, w.next().unwrap(), "message {bytes:02X?}");
            if let Some(mode) = w.next() {
                let (_, _, b) = &hits[0];
                assert_eq!(
                    b.pad_mode.as_deref(),
                    Some(mode),
                    "pad mode of {bytes:02X?}"
                );
                if ev.pressed {
                    expected_ui.push((name.clone(), mode.to_string(), w.next().is_some()));
                }
            }
            for (h, t, _) in hits {
                execute(&ctl, &mut r, h, t, &tx);
            }
            checked += 1;
        }
        assert!(checked > 40, "{checked} messages");
        // The pads: first the mode the pad belongs to, then the pad itself
        // (Shift pressed on the device: the Shift variant).
        let ui: Vec<String> = rx
            .try_iter()
            .filter_map(|m| match m {
                MidiUi::Pad {
                    deck,
                    pad,
                    pressed: true,
                    shift,
                } => Some(format!("pad {deck} {pad} {shift}")),
                MidiUi::PadMode { deck, mode } => Some(format!("mode {deck} {mode:?}")),
                _ => None,
            })
            .collect();
        assert_eq!(
            ui,
            vec![
                "mode 0 HotCues",
                "pad 0 0 false",
                "mode 0 Loop",
                "pad 0 2 false",
                "mode 1 Fx",
                "pad 1 1 false",
                "mode 1 Sampler",
                "pad 1 4 false",
                // Shift: the hot cue pad deletes, the FX pad is the Shift variant.
                "mode 0 HotCues",
                "pad 0 1 true",
                "mode 1 Fx",
                "pad 1 1 true",
            ]
        );
        assert_eq!(expected_ui.len(), 6);
        // The jog of the Starlight: 0x01 clockwise, 0x7F backwards.
        let ev = midi::parse(&[0xB1, 0x0A, 0x7F]).unwrap();
        assert_eq!(midi::RelEncoding::default().decode(ev.raw), -1);
    }

    /// A recording made with the MIDI monitor runs through a mapping; the
    /// actions and control values it causes are checked. Recordings of real
    /// devices go next to it in `tests/midi/` (see docs/mappings.md).
    #[test]
    fn replayed_recording_drives_the_mapping() {
        use crate::control::ControlState;
        let engine = core_audio::Engine::start(&core_audio::AudioConfig::default(), true);
        let ctl = Ctl {
            engine: engine.controller(),
            state: std::sync::Arc::new(ControlState::default()),
        };
        let sh = ctl.engine.shared.clone();
        let m = Mapping::parse(include_str!("../tests/midi/test-controller.toml")).unwrap();
        assert!(m.matches_port("2- Replay Test"));
        let mut r: Router<Target> = Router::new(m, parse);
        let (tx, rx) = crossbeam_channel::unbounded();
        // Starting values: the fader in the middle, the bass knob flat.
        sh.decks[0].fader.set(0.5);
        let master = sh.mixer.master_volume.get();
        let rec = midi::monitor::parse_recording(include_str!("../tests/midi/test-controller.rec"));
        assert_eq!(rec.len(), 26);
        let mut outcomes = Vec::new();
        let mut eq_after = Vec::new();
        for (t, bytes) in rec {
            let ev = midi::parse(&bytes).unwrap();
            let mut hits = Vec::new();
            let o = r.handle(&ev, |e, h| hits.push((h, e.target)));
            for (h, tg) in hits {
                execute(&ctl, &mut r, h, tg, &tx);
            }
            outcomes.push(o);
            if (300..=320).contains(&t) {
                eq_after.push(core_audio::dsp::eq_gain_to_knob(sh.decks[1].eq[0].get()));
            }
        }
        // PFL toggled once (press only).
        assert!(sh.decks[0].pfl.get());
        // Fader near its value: taken over at once.
        assert!((sh.decks[0].fader.get() - 63.0 / 127.0).abs() < 1e-4);
        // 14-bit pitch: centre.
        assert!(sh.decks[0].pitch.get().abs() < 1e-3);
        // Soft takeover: the far bass value waited, then it followed.
        assert!((eq_after[0] - 0.5).abs() < 0.01, "far value ignored");
        assert!(
            (eq_after[2] - 80.0 / 127.0).abs() < 0.01,
            "follows after reaching it"
        );
        // Crossfader left.
        assert!((sh.mixer.crossfader.get() + 1.0).abs() < 1e-4);
        // The master knob is the device's own: untouched.
        assert_eq!(sh.mixer.master_volume.get(), master);
        assert_eq!(outcomes[10], midi::compiled::Outcome::Ignored);
        // Shift + Sync = keylock (release after Shift still on the Shift
        // layer, so nothing else fired).
        assert!(sh.decks[0].keylock.get());
        assert_eq!(outcomes.last(), Some(&midi::compiled::Outcome::Unbound));
        // GUI messages: pad press/release, pad mode, load right, browse.
        let msgs: Vec<String> = rx
            .try_iter()
            .map(|m| match m {
                MidiUi::Pad {
                    deck,
                    pad,
                    pressed,
                    shift,
                } => format!("pad {deck} {pad} {pressed} {shift}"),
                MidiUi::PadMode { deck, mode } => format!("mode {deck} {mode:?}"),
                MidiUi::Action(a) => format!("action {}", a.id()),
                MidiUi::Browse(n) => format!("browse {n}"),
                MidiUi::Learned(..) => "learned".into(),
            })
            .collect();
        assert_eq!(
            msgs,
            vec![
                // Sync went straight to the engine (MIDI thread), not here.
                "pad 0 0 true false".to_string(),
                "pad 0 0 false false".into(),
                "mode 0 Loop".into(),
                "action deck2.load".into(),
                "browse -2".into(),
                "browse -1".into(),
            ]
        );
    }
}
