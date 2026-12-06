//! The CrateDeck side of the Mixxx script layer: what scripts read (from the
//! shared status the audio engine publishes, in Mixxx's ranges) and what
//! they do (the same code paths as the native MIDI targets, `control.rs`).
//! Runs on the script thread, never in the audio callback.

use std::collections::{HashMap, HashSet};

use core_audio::dsp::{eq_gain_to_knob, trim_gain_to_knob};
use core_audio::Shared;
use crossbeam_channel::Sender;
use midi::takeover::Takeover;
use mixxx_script::bridge::Backend;

use crate::app::MidiUi;
use crate::control::Ctl;
use crate::midi_targets::{parse, Cont, Target};
use crate::shortcuts::{Action, DeckAction};

/// `[Channel2]` → deck index 1.
fn deck_of(group: &str) -> Option<usize> {
    let n: usize = group
        .strip_prefix("[Channel")?
        .strip_suffix(']')?
        .parse()
        .ok()?;
    (1..=4).contains(&n).then_some(n - 1)
}

fn b(v: bool) -> f64 {
    if v {
        1.0
    } else {
        0.0
    }
}

/// A value for a script, in Mixxx's range (`None` = CrateDeck has no such
/// state). Pure: reads the published status only.
pub fn mixxx_get(sh: &Shared, group: &str, key: &str) -> Option<f64> {
    if let Some(d) = deck_of(group) {
        let (st, p) = (&sh.deck_status[d], &sh.decks[d]);
        let v = match key {
            "play" | "play_indicator" => b(st.playing.get()),
            "cue_indicator" => {
                b(!st.playing.get() && (st.position.get() - st.cue_point.get()).abs() < 0.02)
            }
            "sync_enabled" => b(st.sync.get()),
            "sync_leader" => b(st.leader.get()),
            "pfl" => b(p.pfl.get()),
            "keylock" => b(p.keylock.get()),
            "slip_enabled" => b(p.slip.get()),
            "loop_enabled" => b(st.loop_active.get()),
            "volume" => f64::from(p.fader.get()),
            "pregain" => f64::from(trim_gain_to_knob(p.gain.get())) * 2.0,
            "rate" => f64::from(p.pitch.get()),
            "rateRange" => f64::from(p.pitch_range.get()),
            "duration" => st.duration.get(),
            "track_loaded" => b(st.duration.get() > 0.0),
            "playposition" => {
                let dur = st.duration.get();
                if dur > 0.0 {
                    (st.position.get() / dur).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }
            "VuMeter" | "vu_meter" | "VuMeterL" | "VuMeterR" => {
                f64::from(st.peak[0].get().max(st.peak[1].get()).clamp(0.0, 1.0))
            }
            "quantize" => b(sh.mixer.quantize.get()),
            // CrateDeck publishes no loop positions: Mixxx's "no loop" value.
            "loop_start_position" | "loop_end_position" => -1.0,
            k => {
                let n: usize = k
                    .strip_prefix("hotcue_")?
                    .split('_')
                    .next()?
                    .parse()
                    .ok()
                    .filter(|n| (1..=8).contains(n))?;
                if k.ends_with("_enabled") || k.ends_with("_status") {
                    b(st.hot_cues[n - 1].get() >= 0.0)
                } else {
                    return None;
                }
            }
        };
        return Some(v);
    }
    if let Some(d) = group
        .strip_prefix("[EqualizerRack1_[Channel")
        .and_then(|r| r.strip_suffix("]_Effect1]"))
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| (1..=4).contains(n))
        .map(|n| n - 1)
    {
        let band = match key {
            "parameter1" => 0,
            "parameter2" => 1,
            "parameter3" => 2,
            _ => return None,
        };
        return Some(f64::from(eq_gain_to_knob(sh.decks[d].eq[band].get())) * 2.0);
    }
    if let Some(d) = group
        .strip_prefix("[QuickEffectRack1_[Channel")
        .and_then(|r| r.strip_suffix("]]"))
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| (1..=4).contains(n))
        .map(|n| n - 1)
    {
        return (key == "super1").then(|| f64::from((sh.decks[d].filter.get() + 1.0) * 0.5));
    }
    if let Some(n) = group
        .strip_prefix("[Sampler")
        .and_then(|r| r.strip_suffix(']'))
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| (1..=core_audio::params::SAMPLER_SLOTS).contains(n))
    {
        let s = &sh.sampler_status.slots[n - 1];
        return match key {
            "play" | "play_indicator" => Some(b(s.playing.get())),
            "track_loaded" => Some(b(s.loaded.get())),
            _ => None,
        };
    }
    match (group, key) {
        ("[App]", "num_samplers") => Some(core_audio::params::SAMPLER_SLOTS as f64),
        ("[Master]", "crossfader") => Some(f64::from(sh.mixer.crossfader.get())),
        ("[Master]", "headMix") => Some(f64::from(sh.mixer.cue_mix.get()) * 2.0 - 1.0),
        ("[Master]", "headGain") => Some(f64::from(sh.mixer.cue_volume.get())),
        ("[Master]", "gain") => Some(f64::from(sh.mixer.master_volume.get())),
        ("[Master]", "VuMeterL") => Some(f64::from(sh.master.peak[0].get().clamp(0.0, 1.0))),
        ("[Master]", "VuMeterR") => Some(f64::from(sh.master.peak[1].get().clamp(0.0, 1.0))),
        ("[Master]", "samplerate") => Some(f64::from(sh.master.sample_rate.get())),
        _ => None,
    }
}

/// The app's backend for the script thread.
pub struct AppBackend {
    ctl: Ctl,
    ui: Sender<MidiUi>,
    out: Sender<Vec<u8>>,
    soft: HashSet<String>,
    takeover: HashMap<String, Takeover>,
}

impl AppBackend {
    /// A backend: `out` carries raw MIDI to the controller (the GUI thread
    /// owns the port), `ui` the actions only the GUI can do.
    pub fn new(ctl: Ctl, ui: Sender<MidiUi>, out: Sender<Vec<u8>>) -> Self {
        Self {
            ctl,
            ui,
            out,
            soft: HashSet::new(),
            takeover: HashMap::new(),
        }
    }

    fn perform(&self, a: Action, pressed: bool) {
        if !self.ctl.perform(a, pressed) && pressed {
            let _ = self.ui.send(MidiUi::Action(a));
        }
    }
}

impl Backend for AppBackend {
    fn button(&mut self, target: &str, pressed: bool) {
        match parse(target) {
            Some(Target::Action(a)) => self.perform(a, pressed),
            Some(Target::Side(s, da)) => {
                self.perform(Action::Deck(self.ctl.side_deck(s), da), pressed)
            }
            Some(Target::Load(s)) if pressed => {
                self.perform(Action::Deck(self.ctl.side_deck(s), DeckAction::Load), true)
            }
            _ => {}
        }
    }

    fn absolute(&mut self, target: &str, value: f64) {
        let v = value as f32;
        match parse(target) {
            Some(Target::Deck(rf, c)) => {
                let d = rf.deck(&self.ctl);
                if self.soft.contains(target) {
                    if let Some(cur) = self.ctl.cont_value(d, c) {
                        if !self
                            .takeover
                            .entry(target.to_string())
                            .or_default()
                            .feed(v, cur)
                        {
                            return;
                        }
                    }
                }
                self.ctl.apply_cont(d, c, v, 0);
            }
            Some(Target::Global(g)) => {
                if self.soft.contains(target) {
                    if let Some(cur) = self.ctl.global_value(g) {
                        if !self
                            .takeover
                            .entry(target.to_string())
                            .or_default()
                            .feed(v, cur)
                        {
                            return;
                        }
                    }
                }
                self.ctl.apply_global(g, v);
            }
            _ => {}
        }
    }

    fn relative(&mut self, target: &str, steps: i32) {
        match parse(target) {
            Some(Target::Deck(rf, c)) => self.ctl.apply_cont(rf.deck(&self.ctl), c, 0.0, steps),
            Some(Target::Browse) => {
                let _ = self.ui.send(MidiUi::Browse(steps));
            }
            _ => {}
        }
    }

    fn get(&mut self, group: &str, key: &str) -> Option<f64> {
        mixxx_get(&self.ctl.engine.shared, group, key)
    }

    fn scratch_enable(&mut self, deck: u32, intervals: f64, rpm: f64, _alpha: f64, _beta: f64) {
        let d = (deck as usize).saturating_sub(1);
        if intervals > 0.0 && rpm > 0.0 {
            // Seconds of audio per step of the wheel at this record speed.
            self.ctl.state.jog_secs_per_tick.set(60.0 / rpm / intervals);
        }
        self.perform(Action::Deck(d, DeckAction::JogTouch), true);
    }

    fn scratch_tick(&mut self, deck: u32, ticks: f64) {
        let d = (deck as usize).saturating_sub(1);
        self.ctl.apply_cont(d, Cont::Jog, 0.0, ticks.round() as i32);
    }

    fn scratch_disable(&mut self, deck: u32) {
        let d = (deck as usize).saturating_sub(1);
        self.perform(Action::Deck(d, DeckAction::JogTouch), false);
    }

    fn is_scratching(&mut self, deck: u32) -> bool {
        let d = (deck as usize).saturating_sub(1);
        d < core_audio::NUM_DECKS && self.ctl.engine.shared.decks[d].jog_touch.get()
    }

    fn brake(&mut self, deck: u32, on: bool) {
        if on {
            self.perform(
                Action::Deck((deck as usize).saturating_sub(1), DeckAction::Brake),
                true,
            );
        }
    }

    fn spinback(&mut self, deck: u32, on: bool) {
        if on {
            self.perform(
                Action::Deck((deck as usize).saturating_sub(1), DeckAction::Spinback),
                true,
            );
        }
    }

    fn soft_start(&mut self, deck: u32, on: bool) {
        // CrateDeck has no soft start: starting is playing.
        if on {
            self.perform(
                Action::Deck((deck as usize).saturating_sub(1), DeckAction::Play),
                true,
            );
        }
    }

    fn soft_takeover(&mut self, group: &str, key: &str, on: bool) {
        if let Some(t) = midi::mixxx::table::control(group, key) {
            if on {
                self.soft.insert(t.target);
            } else {
                self.soft.remove(&t.target);
            }
        }
    }

    fn soft_takeover_ignore_next(&mut self, group: &str, key: &str) {
        if let Some(t) = midi::mixxx::table::control(group, key) {
            if let Some(tk) = self.takeover.get_mut(&t.target) {
                tk.reset();
            }
        }
    }

    fn send_midi(&mut self, bytes: &[u8]) {
        let _ = self.out.try_send(bytes.to_vec());
    }

    fn log(&mut self, text: &str) {
        tracing::info!("Mixxx-Skript: {text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_read_the_published_status_in_mixxx_ranges() {
        let sh = Shared::new();
        sh.deck_status[0].playing.set(true);
        sh.deck_status[0].duration.set(200.0);
        sh.deck_status[0].position.set(50.0);
        sh.decks[1].fader.set(0.25);
        sh.decks[0].pitch.set(-0.5);
        sh.decks[0].pitch_range.set(0.08);
        sh.deck_status[0].hot_cues[2].set(12.0);
        sh.deck_status[0].hot_cues[0].set(-1.0);
        sh.mixer.crossfader.set(-1.0);
        sh.mixer.cue_mix.set(0.5);
        sh.mixer.quantize.set(true);
        let g = |gr: &str, k: &str| mixxx_get(&sh, gr, k);
        assert_eq!(g("[Channel1]", "play"), Some(1.0));
        assert_eq!(g("[Channel2]", "play"), Some(0.0));
        assert_eq!(g("[Channel1]", "playposition"), Some(0.25));
        assert_eq!(g("[Channel1]", "duration"), Some(200.0));
        assert_eq!(g("[Channel1]", "track_loaded"), Some(1.0));
        assert_eq!(g("[Channel2]", "track_loaded"), Some(0.0));
        assert_eq!(g("[Channel2]", "volume"), Some(0.25));
        assert_eq!(g("[Channel1]", "rate"), Some(-0.5));
        assert!((g("[Channel1]", "rateRange").unwrap() - 0.08).abs() < 1e-6);
        assert_eq!(g("[Channel1]", "hotcue_3_enabled"), Some(1.0));
        assert_eq!(g("[Channel1]", "hotcue_1_status"), Some(0.0));
        assert_eq!(g("[Channel1]", "hotcue_9_enabled"), None);
        assert_eq!(g("[Master]", "crossfader"), Some(-1.0));
        assert_eq!(g("[Master]", "headMix"), Some(0.0), "0..1 → −1..1");
        assert_eq!(g("[Channel1]", "quantize"), Some(1.0));
        assert_eq!(g("[App]", "num_samplers"), Some(16.0));
        assert_eq!(g("[Channel1]", "loop_start_position"), Some(-1.0));
        assert_eq!(g("[Channel1]", "nonsense"), None);
        assert_eq!(g("[Library]", "x"), None);
        // Every state the table calls readable has a value.
        for k in midi::mixxx::table::CHANNEL_READS {
            assert!(g("[Channel1]", k).is_some(), "{k}");
        }
        // EQ centre is 1 in Mixxx's 0..4.
        assert!(
            (g("[EqualizerRack1_[Channel1]_Effect1]", "parameter1").unwrap() - 1.0).abs() < 0.05
        );
    }
}
