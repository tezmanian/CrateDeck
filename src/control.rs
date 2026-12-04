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
}

impl Default for ControlState {
    fn default() -> Self {
        Self {
            loop_beats: std::array::from_fn(|_| AtomicF64::new(4.0)),
            jump_beats: std::array::from_fn(|_| AtomicF64::new(4.0)),
            jog_bend: Default::default(),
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
                    _ if !pressed => {}
                    DeckAction::Play => {
                        self.engine.send(Command::TogglePlay(d));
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
                    DeckAction::JumpBack => {
                        self.engine.send(Command::BeatJump {
                            deck: d,
                            beats: -self.state.jump_beats[d].get(),
                        });
                    }
                    DeckAction::Load
                    | DeckAction::GridDownbeat
                    | DeckAction::GridBeat
                    | DeckAction::GridEarlier
                    | DeckAction::GridLater
                    | DeckAction::BpmUp
                    | DeckAction::BpmDown
                    | DeckAction::BpmDouble
                    | DeckAction::BpmHalve
                    | DeckAction::TapTempo
                    | DeckAction::GridLock => return false,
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
            Action::LibUp | Action::LibDown | Action::FocusSearch | Action::ToggleRecord => false,
        }
    }

    /// Apply a continuous MIDI control (`value` 0..1 or relative ticks).
    /// Returns `true` if the target was recognised.
    pub fn continuous(&self, target: &str, value: f32, relative: i32) -> bool {
        let sh = &self.engine.shared;
        if let Some(rest) = target.strip_prefix("mixer.") {
            match rest {
                "crossfader" => sh.mixer.crossfader.set(value * 2.0 - 1.0),
                "master" => sh.mixer.master_volume.set(value * 1.25),
                "cue_mix" => sh.mixer.cue_mix.set(value),
                "cue_volume" => sh.mixer.cue_volume.set(value * 1.25),
                _ => return false,
            }
            return true;
        }
        for (u, fx) in sh.fx.iter().enumerate() {
            if let Some(rest) = target.strip_prefix(&format!("fx{}.", u + 1)) {
                match rest {
                    "wet" => fx.wet.set(value),
                    "param" => fx.param.set(value),
                    _ => return false,
                }
                return true;
            }
        }
        for d in 0..NUM_DECKS {
            if let Some(rest) = target.strip_prefix(&format!("deck{}.", d + 1)) {
                let p = &sh.decks[d];
                match rest {
                    "volume" => p.fader.set(value),
                    "gain" => p.gain.set(trim_knob_to_gain(value)),
                    "eq_high" => p.eq[2].set(eq_knob_to_gain(value)),
                    "eq_mid" => p.eq[1].set(eq_knob_to_gain(value)),
                    "eq_low" => p.eq[0].set(eq_knob_to_gain(value)),
                    "filter" => p.filter.set(value * 2.0 - 1.0),
                    "pitch" => {
                        if sh.deck_status[d].sync.get() {
                            self.engine.send(Command::SetSync { deck: d, on: false });
                        }
                        p.pitch.set(value * 2.0 - 1.0);
                    }
                    "jog" => {
                        if sh.deck_status[d].playing.get() {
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
                    _ => return false,
                }
                return true;
            }
        }
        false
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
            ("filter", tr("Filter")),
            ("pitch", tr("Pitch-Fader")),
            ("jog", tr("Jogwheel (relativ)")),
        ] {
            v.push((format!("deck{n}.{k}"), format!("Deck {l} – {label}")));
        }
    }
    v.push(("mixer.crossfader".into(), tr("Crossfader").into()));
    v.push(("mixer.master".into(), tr("Master-Lautstärke").into()));
    v.push(("mixer.cue_mix".into(), tr("Kopfhörer Cue/Master").into()));
    v.push(("mixer.cue_volume".into(), tr("Kopfhörer-Lautstärke").into()));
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
