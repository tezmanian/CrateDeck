//! Control layer shared by the GUI, keyboard shortcuts and MIDI.
//!
//! Actions that only touch the engine are executed right here – on the MIDI
//! driver thread for controllers, so a button press reaches the audio thread
//! without waiting for the next GUI frame. Actions that need the GUI (e.g.
//! loading the selected track) are forwarded to it.

use crate::i18n::tr;
use std::sync::Arc;

use core_audio::atomic::{AtomicF32, AtomicF64};
use core_audio::dsp::{eq_knob_to_gain, trim_knob_to_gain};
use core_audio::fx::FxKind;
use core_audio::{Command, Controller, NUM_DECKS, NUM_FX_UNITS};

use crate::shortcuts::{Action, DeckAction};

/// Auto-loop lengths offered in the UI (beats).
pub const LOOP_SIZES: [f64; 11] = [
    1.0 / 32.0,
    1.0 / 16.0,
    1.0 / 8.0,
    0.25,
    0.5,
    1.0,
    2.0,
    4.0,
    8.0,
    16.0,
    32.0,
];

/// Ids of the stems in MIDI targets and actions (vocals, drums, bass, melody).
pub const STEM_IDS: [&str; 4] = ["vocals", "drums", "bass", "melody"];

/// Pitch bend applied while a bend key/button is held.
pub const BEND_AMOUNT: f32 = 0.04;

/// State that belongs to the control surface rather than the engine.
#[derive(Debug)]
pub struct ControlState {
    /// Selected auto-loop length per deck (beats).
    pub loop_beats: [AtomicF64; NUM_DECKS],
    /// Beat-jump size per deck (beats).
    pub jump_beats: [AtomicF64; NUM_DECKS],
    /// Jog wheel bend that decays back to zero (written by MIDI).
    pub jog_bend: [AtomicF32; NUM_DECKS],
    /// Stem volume before muting, restored when the stem is switched on again.
    pub stem_prev: [[AtomicF32; 4]; NUM_DECKS],
    /// Per controller side (0 left, 1 right): the side controls deck C/D
    /// instead of A/B (four-deck mode).
    pub layer: [core_audio::atomic::Flag; 2],
    /// Four decks are in use.
    pub four_decks: core_audio::atomic::Flag,
    /// The deck's key shift was set by KEY SYNC (pressing again resets it).
    pub key_synced: [core_audio::atomic::Flag; NUM_DECKS],
    /// Seconds of audio per jog step while scratching (from the mapping).
    pub jog_secs_per_tick: AtomicF64,
}

impl Default for ControlState {
    fn default() -> Self {
        Self {
            loop_beats: std::array::from_fn(|_| AtomicF64::new(4.0)),
            jump_beats: std::array::from_fn(|_| AtomicF64::new(4.0)),
            jog_bend: Default::default(),
            layer: Default::default(),
            four_decks: core_audio::atomic::Flag::new(false),
            key_synced: std::array::from_fn(|_| core_audio::atomic::Flag::new(false)),
            stem_prev: std::array::from_fn(|_| std::array::from_fn(|_| AtomicF32::new(1.0))),
            jog_secs_per_tick: AtomicF64::new(midi::JogSettings::default().secs_per_tick()),
        }
    }
}

/// Engine + control state, cheap to clone into other threads.
#[derive(Clone)]
pub struct Ctl {
    /// Command sender and shared parameters.
    pub engine: Controller,
    /// Control surface state.
    pub state: Arc<ControlState>,
}

impl Ctl {
    /// Mute a stem (remembering its volume) or switch it on again with the
    /// remembered volume.
    pub fn toggle_stem(&self, d: usize, k: usize) {
        if d >= NUM_DECKS || k >= 4 {
            return;
        }
        let g = &self.engine.shared.decks[d].stems[k];
        let prev = &self.state.stem_prev[d][k];
        if g.get() > 0.001 {
            prev.set(g.get());
            g.set(0.0);
        } else {
            let v = prev.get();
            g.set(if v > 0.001 { v } else { 1.0 });
        }
    }

    /// Execute an action. Returns `false` if the GUI must handle it.
    pub fn perform(&self, action: Action, pressed: bool) -> bool {
        let sh = &self.engine.shared;
        match action {
            Action::Deck(d, a) if d < NUM_DECKS => {
                let p = &sh.decks[d];
                match a {
                    DeckAction::Cue => {
                        self.engine.send(if pressed {
                            Command::CueDown(d)
                        } else {
                            Command::CueUp(d)
                        });
                    }
                    DeckAction::BendUp => p.bend.set(if pressed { BEND_AMOUNT } else { 0.0 }),
                    DeckAction::BendDown => p.bend.set(if pressed { -BEND_AMOUNT } else { 0.0 }),
                    DeckAction::JogTouch => {
                        p.jog_touch.set(pressed);
                        if pressed {
                            // Touching ends a running jog pitch bend.
                            self.state.jog_bend[d].set(0.0);
                            p.bend.set(0.0);
                        }
                    }
                    DeckAction::Censor => {
                        self.engine.send(Command::Censor {
                            deck: d,
                            on: pressed,
                        });
                    }
                    DeckAction::Roll(i) => {
                        self.engine.send(Command::LoopRoll {
                            deck: d,
                            beats: crate::shortcuts::ROLL_SIZES[i as usize % 5],
                            on: pressed,
                        });
                    }
                    DeckAction::HotCue(i) if !pressed => {
                        self.engine.send(Command::HotCueUp {
                            deck: d,
                            index: i as usize,
                        });
                    }
                    _ if !pressed => {}
                    DeckAction::Slip => {
                        p.slip.toggle();
                    }
                    DeckAction::Reverse => {
                        let on = !sh.deck_status[d].reverse.get();
                        self.engine.send(Command::Reverse { deck: d, on });
                    }
                    DeckAction::Brake | DeckAction::Spinback => {
                        self.engine.send(Command::Brake {
                            deck: d,
                            spinback: a == DeckAction::Spinback,
                        });
                    }
                    DeckAction::Play => {
                        self.engine.send(Command::TogglePlay(d));
                    }
                    DeckAction::HotCueClear(i) => {
                        self.engine.send(Command::DeleteHotCue {
                            deck: d,
                            index: i as usize,
                        });
                    }
                    DeckAction::BeatLoop(i) => {
                        self.engine.send(Command::AutoLoop {
                            deck: d,
                            beats: crate::shortcuts::BEATLOOP_SIZES[i as usize % 12].1,
                        });
                    }
                    DeckAction::Stutter => {
                        let cue = sh.deck_status[d].cue_point.get();
                        self.engine.send(Command::Seek {
                            deck: d,
                            seconds: cue,
                        });
                        self.engine.send(Command::Play(d));
                    }
                    DeckAction::ToStart => {
                        self.engine.send(Command::Seek {
                            deck: d,
                            seconds: 0.0,
                        });
                    }
                    DeckAction::SyncMaster => {
                        self.engine.send(Command::SetMaster(Some(d)));
                    }
                    DeckAction::Sync => {
                        self.engine.send(Command::ToggleSync(d));
                    }
                    DeckAction::Keylock => {
                        p.keylock.toggle();
                    }
                    DeckAction::Pfl => {
                        p.pfl.toggle();
                    }
                    DeckAction::HotCue(i) => {
                        self.engine.send(Command::HotCue {
                            deck: d,
                            index: i as usize,
                        });
                    }
                    DeckAction::AutoLoop => {
                        self.engine.send(Command::AutoLoop {
                            deck: d,
                            beats: self.state.loop_beats[d].get(),
                        });
                    }
                    DeckAction::LoopHalve => {
                        if sh.deck_status[d].loop_active.get() {
                            self.engine.send(Command::LoopHalve(d));
                        } else {
                            let b = self.state.loop_beats[d].get();
                            self.state.loop_beats[d].set((b / 2.0).max(LOOP_SIZES[0]));
                        }
                    }
                    DeckAction::LoopDouble => {
                        if sh.deck_status[d].loop_active.get() {
                            self.engine.send(Command::LoopDouble(d));
                        } else {
                            let b = self.state.loop_beats[d].get();
                            self.state.loop_beats[d].set((b * 2.0).min(32.0));
                        }
                    }
                    DeckAction::LoopIn => {
                        self.engine.send(Command::LoopIn(d));
                    }
                    DeckAction::LoopOut => {
                        self.engine.send(Command::LoopOut(d));
                    }
                    DeckAction::Reloop => {
                        self.engine.send(Command::ReloopExit(d));
                    }
                    DeckAction::JumpFwd => {
                        self.engine.send(Command::BeatJump {
                            deck: d,
                            beats: self.state.jump_beats[d].get(),
                        });
                    }
                    DeckAction::StemMute(k) => self.toggle_stem(d, k as usize),
                    DeckAction::KeyDown => self.key_step(d, -1),
                    DeckAction::KeyUp => self.key_step(d, 1),
                    DeckAction::KeyReset => self.set_key_shift(d, 0),
                    DeckAction::JumpBack => {
                        self.engine.send(Command::BeatJump {
                            deck: d,
                            beats: -self.state.jump_beats[d].get(),
                        });
                    }
                    DeckAction::Load
                    | DeckAction::KeySync
                    | DeckAction::GridDownbeat
                    | DeckAction::GridBeat
                    | DeckAction::GridEarlier
                    | DeckAction::GridLater
                    | DeckAction::BpmUp
                    | DeckAction::BpmDown
                    | DeckAction::BpmDouble
                    | DeckAction::BpmHalve
                    | DeckAction::TapTempo
                    | DeckAction::GridLock
                    | DeckAction::GridMarkerAdd
                    | DeckAction::GridMarkerRemove
                    | DeckAction::GridMarkerPrev
                    | DeckAction::GridMarkerNext
                    | DeckAction::MixLink => return false,
                }
                true
            }
            Action::Deck(..) => true,
            Action::XfaderLeft | Action::XfaderRight | Action::XfaderCenter => {
                if pressed {
                    let x = &sh.mixer.crossfader;
                    let v = match action {
                        Action::XfaderLeft => (x.get() - 0.1).max(-1.0),
                        Action::XfaderRight => (x.get() + 0.1).min(1.0),
                        _ => 0.0,
                    };
                    x.set(v);
                }
                true
            }
            Action::FxToggle(u) => {
                if pressed && u < NUM_FX_UNITS {
                    sh.fx[u].enabled.toggle();
                }
                true
            }
            Action::FxAssign(u, d) => {
                if pressed && (u as usize) < NUM_FX_UNITS && d < 32 {
                    let a = &sh.fx[u as usize].assign;
                    a.set(a.get() ^ (1 << d));
                }
                true
            }
            Action::FxEffect(u, k) => {
                if pressed && (u as usize) < NUM_FX_UNITS {
                    let f = &sh.fx[u as usize];
                    let kind =
                        [FxKind::Echo, FxKind::Reverb, FxKind::Flanger][k as usize % 3] as u32;
                    if f.enabled.get() && f.kind.get() == kind {
                        f.enabled.set(false);
                    } else {
                        f.kind.set(kind);
                        f.enabled.set(true);
                    }
                }
                true
            }
            Action::FxNext(u) => {
                if pressed && (u as usize) < NUM_FX_UNITS {
                    let f = &sh.fx[u as usize];
                    f.kind.set((f.kind.get() + 1) % 6);
                }
                true
            }
            Action::SidebarStep(_) => false,
            Action::SamplerSlot(k) => {
                let k = k as usize;
                self.engine.send(if pressed {
                    Command::SamplerTrigger(k)
                } else {
                    Command::SamplerRelease(k)
                });
                true
            }
            Action::SamplerStopAll => {
                if pressed {
                    self.engine.send(Command::SamplerStopAll);
                }
                true
            }
            Action::SideToggle(s) => {
                if pressed {
                    self.toggle_side(s as usize);
                }
                true
            }
            Action::SamplerPage | Action::SampleRecord => false,
            Action::AutomixToggle | Action::AutomixSkip | Action::AutomixReselect => false,
            Action::GridToggle | Action::ChannelFx(_) | Action::ChannelFxNext => false,
            Action::LibUp
            | Action::LibDown
            | Action::FocusSearch
            | Action::ToggleRecord
            | Action::Sandbox => false,
        }
    }

    #[cfg(test)]
    /// Apply a continuous MIDI control given by name (`value` 0..1 or
    /// relative ticks). Returns `true` if the target was recognised.
    pub fn continuous(&self, target: &str, value: f32, relative: i32) -> bool {
        use crate::midi_targets::{parse, Target};
        match parse(target) {
            Some(Target::Deck(r, c)) => {
                self.apply_cont(r.deck(self), c, value, relative);
                true
            }
            Some(Target::Global(g)) => {
                self.apply_global(g, value);
                true
            }
            _ => false,
        }
    }

    /// A mixer/global control.
    pub fn apply_global(&self, g: crate::midi_targets::Global, value: f32) {
        use crate::midi_targets::Global;
        let sh = &self.engine.shared;
        match g {
            Global::SamplerVolume => sh.sampler.volume.set(value.clamp(0.0, 1.0)),
            Global::SamplerFilter => sh.sampler.filter.set(value * 2.0 - 1.0),
            Global::Crossfader => sh.mixer.crossfader.set(value * 2.0 - 1.0),
            Global::Master => sh.mixer.master_volume.set(value * 1.25),
            Global::CueMix => sh.mixer.cue_mix.set(value),
            Global::CueVolume => sh.mixer.cue_volume.set(value * 1.25),
            Global::FxWet(u) => sh.fx[u].wet.set(value),
            Global::FxParam(u) => sh.fx[u].param.set(value),
        }
    }

    /// A continuous control of deck `d`.
    pub fn apply_cont(&self, d: usize, c: crate::midi_targets::Cont, value: f32, relative: i32) {
        use crate::midi_targets::Cont;
        if d >= NUM_DECKS {
            return;
        }
        let sh = &self.engine.shared;
        let p = &sh.decks[d];
        match c {
            Cont::Volume => p.fader.set(value),
            Cont::Gain => p.gain.set(trim_knob_to_gain(value)),
            Cont::EqHigh => p.eq[2].set(eq_knob_to_gain(value)),
            Cont::EqMid => p.eq[1].set(eq_knob_to_gain(value)),
            Cont::EqLow => p.eq[0].set(eq_knob_to_gain(value)),
            Cont::Filter => p.filter.set(value * 2.0 - 1.0),
            Cont::KeyShift => self.set_key_shift(d, (value * 12.0 - 6.0).round() as i32),
            Cont::StemVolume(k) => p.stems[k].set(value.clamp(0.0, 1.0)),
            Cont::StemFilter(k) => p.stem_filter[k].set(value * 2.0 - 1.0),
            Cont::Pitch => {
                if sh.deck_status[d].sync.get() {
                    self.engine.send(Command::SetSync { deck: d, on: false });
                }
                p.pitch.set(value * 2.0 - 1.0);
            }
            Cont::JogSeek => {
                // Shift + jog: fast winding, four times the scratch speed.
                let pos = sh.deck_status[d].position.get();
                self.engine.send(Command::Seek {
                    deck: d,
                    seconds: (pos + relative as f64 * self.state.jog_secs_per_tick.get() * 4.0)
                        .max(0.0),
                });
            }
            Cont::Jog | Cont::JogBend => {
                if c == Cont::Jog && p.jog_touch.get() {
                    // Top of the wheel touched: scratch, the record follows
                    // the platter (also on a stopped deck).
                    p.jog_delta
                        .add(relative as f64 * self.state.jog_secs_per_tick.get());
                } else if sh.deck_status[d].playing.get() {
                    // Turned at the edge: pitch bend that decays.
                    let b = &self.state.jog_bend[d];
                    b.set((b.get() + relative as f32 * 0.004).clamp(-0.3, 0.3));
                } else {
                    let pos = sh.deck_status[d].position.get();
                    self.engine.send(Command::Seek {
                        deck: d,
                        seconds: (pos + relative as f64 * 0.01).max(0.0),
                    });
                }
            }
        }
    }
}

/// MIDI targets that take a continuous value, with labels.
pub fn continuous_targets() -> Vec<(String, String)> {
    let mut v = Vec::new();
    for d in 0..NUM_DECKS {
        let l = crate::shortcuts::deck_letter(d);
        let n = d + 1;
        for (k, label) in [
            ("volume", tr("Kanalfader")),
            ("gain", tr("Gain")),
            ("eq_high", tr("EQ Höhen")),
            ("eq_mid", tr("EQ Mitten")),
            ("eq_low", tr("EQ Bass")),
            ("filter", tr("Filter / Kanal-FX")),
            ("pitch", tr("Pitch-Fader")),
            ("jog", tr("Jog drehen (relativ)")),
        ] {
            v.push((format!("deck{n}.{k}"), format!("Deck {l} – {label}")));
        }
        v.push((
            format!("deck{n}.key_shift"),
            tf!(
                "Deck {l} – Key Shift (−6 … +6)",
                "Deck {l} – key shift (−6 … +6)"
            ),
        ));
        for (k, id) in STEM_IDS.iter().enumerate() {
            let name = tr(crate::ui::deck::STEM_LONG[k]);
            v.push((
                format!("deck{n}.stem_{id}_volume"),
                tf!(
                    "Deck {l} – Stem {name} Lautstärke",
                    "Deck {l} – stem {name} volume"
                ),
            ));
            v.push((
                format!("deck{n}.stem_{id}_filter"),
                tf!(
                    "Deck {l} – Stem {name} Filter",
                    "Deck {l} – stem {name} filter"
                ),
            ));
        }
    }
    v.push(("mixer.crossfader".into(), tr("Crossfader").into()));
    v.push(("mixer.master".into(), tr("Master-Lautstärke").into()));
    v.push(("mixer.cue_mix".into(), tr("Kopfhörer Cue/Master").into()));
    v.push(("mixer.cue_volume".into(), tr("Kopfhörer-Lautstärke").into()));
    v.push(("sampler.volume".into(), tr("Sampler – Lautstärke").into()));
    v.push(("sampler.filter".into(), tr("Sampler – Filter").into()));
    for u in 0..NUM_FX_UNITS {
        v.push((
            format!("fx{}.wet", u + 1),
            format!("FX {} – Dry/Wet", u + 1),
        ));
        v.push((
            format!("fx{}.param", u + 1),
            format!("FX {} – Parameter", u + 1),
        ));
    }
    v
}

impl Ctl {
    /// Deck a controller side (0 left, 1 right) controls right now.
    pub fn side_deck(&self, side: usize) -> usize {
        let side = side % 2;
        if self.state.four_decks.get() && self.state.layer[side].get() {
            side + 2
        } else {
            side
        }
    }

    /// Switch a side between A/C or B/D (only with four decks).
    pub fn toggle_side(&self, side: usize) {
        if self.state.four_decks.get() {
            self.state.layer[side % 2].toggle();
        }
    }

    /// MIDI: bindings for decks A/B follow the side switch (so a two-deck
    /// controller can play four decks). Bindings to C/D stay as they are.
    pub fn route_midi(&self, a: Action) -> Action {
        match a {
            Action::Deck(d, da) if d < 2 => Action::Deck(self.side_deck(d), da),
            other => other,
        }
    }

    /// Same for continuous targets ("deck1.volume" → "deck3.volume").
    #[cfg(test)]
    pub fn route_target(&self, target: &str) -> String {
        for d in 0..2 {
            if let Some(rest) = target.strip_prefix(&format!("deck{}.", d + 1)) {
                return format!("deck{}.{rest}", self.side_deck(d) + 1);
            }
        }
        target.to_string()
    }
}

#[cfg(test)]
mod side_tests {
    use super::*;
    use crate::shortcuts::{Action, DeckAction};

    fn ctl() -> Ctl {
        let engine = core_audio::Engine::start(&core_audio::AudioConfig::default(), true);
        Ctl {
            engine: engine.controller(),
            state: Arc::new(ControlState::default()),
        }
    }

    #[test]
    fn jog_touch_scratches_and_the_edge_bends() {
        let c = ctl();
        let p = &c.engine.shared.decks[0];
        let enc = midi::RelEncoding::Offset64;
        // Touched: steps move the record by the mapping's seconds per step.
        assert!(c.perform(Action::Deck(0, DeckAction::JogTouch), true));
        assert!(p.jog_touch.get());
        c.state.jog_secs_per_tick.set(1.8 / 512.0);
        assert!(c.continuous("deck1.jog", 0.0, enc.decode(64 + 8)));
        assert!(c.continuous("deck1.jog", 0.0, enc.decode(64 - 2)));
        assert!((p.jog_delta.take() - 6.0 * 1.8 / 512.0).abs() < 1e-12);
        // Let go: turning no longer scratches.
        c.perform(Action::Deck(0, DeckAction::JogTouch), false);
        assert!(!p.jog_touch.get());
        c.engine.shared.deck_status[0].playing.set(true);
        c.continuous("deck1.jog", 0.0, 5);
        assert_eq!(p.jog_delta.take(), 0.0);
        assert!(c.state.jog_bend[0].get() > 0.0, "edge turn = pitch bend");
        // The jog touch is a momentary MIDI action.
        assert!(Action::Deck(0, DeckAction::JogTouch).is_momentary());
    }

    #[test]
    fn side_switch_routes_the_same_control_to_the_active_deck() {
        let c = ctl();
        let play_a = Action::Deck(0, DeckAction::Play);
        // Two-deck mode: no routing even if the layer flag is set.
        c.state.layer[0].set(true);
        assert_eq!(c.route_midi(play_a), play_a);
        c.state.layer[0].set(false);
        c.state.four_decks.set(true);
        assert_eq!(c.route_midi(play_a), play_a);
        c.toggle_side(0);
        assert_eq!(c.route_midi(play_a), Action::Deck(2, DeckAction::Play));
        assert_eq!(c.route_target("deck1.volume"), "deck3.volume");
        // The right side is independent.
        assert_eq!(c.route_target("deck2.eq_low"), "deck2.eq_low");
        c.toggle_side(1);
        assert_eq!(
            c.route_midi(Action::Deck(1, DeckAction::Sync)),
            Action::Deck(3, DeckAction::Sync)
        );
        // Explicit C/D bindings and mixer targets are untouched.
        assert_eq!(
            c.route_midi(Action::Deck(2, DeckAction::Cue)),
            Action::Deck(2, DeckAction::Cue)
        );
        assert_eq!(c.route_target("mixer.crossfader"), "mixer.crossfader");
        // The routed target really moves deck C's fader.
        assert!(c.continuous(&c.route_target("deck1.volume"), 0.25, 0));
        assert!((c.engine.shared.decks[2].fader.get() - 0.25).abs() < 1e-6);
        assert!((c.engine.shared.decks[0].fader.get() - 0.25).abs() > 1e-3);
    }
}
