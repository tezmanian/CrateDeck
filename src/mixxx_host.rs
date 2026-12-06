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
            "bpm" => st.bpm.get() * st.tempo.get(),
            "file_bpm" => st.bpm.get(),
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
            // Loop positions in samples (both channels), −1 without a loop.
            "loop_start_position" | "loop_end_position" => {
                let s = if key == "loop_start_position" {
                    st.loop_in.get()
                } else {
                    st.loop_out.get()
                };
                if s < 0.0 {
                    -1.0
                } else {
                    (s * f64::from(sh.master.sample_rate.get()) * 2.0).round()
                }
            }
            // A light that flashes at the start of every beat.
            "beat_active" => b(st.playing.get() && st.beat_phase.get() < 0.2),
            k if k.starts_with("beatloop_") && k.ends_with("_enabled") => {
                let size: f64 = k
                    .strip_prefix("beatloop_")?
                    .strip_suffix("_enabled")?
                    .parse()
                    .ok()?;
                let (bpm, len) = (st.bpm.get(), st.loop_out.get() - st.loop_in.get());
                b(st.loop_active.get()
                    && bpm > 0.0
                    && len > 0.0
                    && (len * bpm / 60.0 - size).abs() < size * 0.02 + 1e-3)
            }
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
    // Effect units (CrateDeck: two units with one effect each, see
    // `table::EFFECT_SLOTS`).
    if let Some(u) = group
        .strip_prefix("[EffectRack1_EffectUnit")
        .and_then(|r| r.split(['_', ']']).next())
        .and_then(|u| u.parse::<usize>().ok())
        .filter(|u| (1..=core_audio::NUM_FX_UNITS).contains(u))
    {
        let f = &sh.fx[u - 1];
        if let Some(m) = key
            .strip_prefix("group_[Channel")
            .and_then(|r| r.strip_suffix("]_enable"))
            .and_then(|m| m.parse::<usize>().ok())
            .filter(|m| (1..=4).contains(m))
        {
            return Some(b(f.assign.get() & (1 << (m - 1)) != 0));
        }
        if key == "enabled" {
            // Unit: `[EffectRack1_EffectUnitN]`; slot: `…_EffectK`.
            return Some(
                match group
                    .rsplit_once("_Effect")
                    .filter(|(_, k)| k.starts_with(|c: char| c.is_ascii_digit()))
                {
                    Some((_, k)) => {
                        let slot: u32 = k.strip_suffix(']')?.parse().ok()?;
                        let kind = [
                            core_audio::fx::FxKind::Echo,
                            core_audio::fx::FxKind::Reverb,
                            core_audio::fx::FxKind::Flanger,
                        ]
                        .get((slot as usize).checked_sub(1)?)?;
                        b(f.enabled.get() && f.kind.get() == *kind as u32)
                    }
                    None => b(f.enabled.get()),
                },
            );
        }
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

/// A HID device as a script sees it (`controller.send`, `getFeatureReport`).
pub trait HidIo: Send + Sync {
    /// Send a report (`id` 0 = unnumbered).
    fn send(&self, kind: mixxx_script::HidReport, id: u8, data: &[u8]);
    /// Read a report on request (empty = none).
    fn get(&self, kind: mixxx_script::HidReport, id: u8) -> Vec<u8>;
}

/// The app's backend for the script thread.
pub struct AppBackend {
    ctl: Ctl,
    ui: Sender<MidiUi>,
    out: Sender<Vec<u8>>,
    hid: Option<std::sync::Arc<dyn HidIo>>,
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
            hid: None,
            soft: HashSet::new(),
            takeover: HashMap::new(),
        }
    }

    /// The HID device this script talks to.
    pub fn with_hid(mut self, io: std::sync::Arc<dyn HidIo>) -> Self {
        self.hid = Some(io);
        self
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

    fn send_hid(&mut self, kind: mixxx_script::HidReport, id: u8, data: &[u8]) {
        if let Some(io) = &self.hid {
            io.send(kind, id, data);
        }
    }

    fn get_hid(&mut self, kind: mixxx_script::HidReport, id: u8) -> Vec<u8> {
        self.hid
            .as_ref()
            .map(|io| io.get(kind, id))
            .unwrap_or_default()
    }

    fn log(&mut self, text: &str) {
        tracing::info!("Mixxx-Skript: {text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every target the translation table hands out is a target the app
    /// knows (and does something with).
    #[test]
    fn every_target_of_the_table_exists_in_the_app() {
        use midi::mixxx::table;
        let mut targets = Vec::new();
        for n in 1..=4 {
            let g = format!("[Channel{n}]");
            for (k, _, _) in table::CHANNEL_CONTROLS {
                targets.push(table::control(&g, k).unwrap().target);
            }
            for k in 1..=8 {
                targets.push(
                    table::control(&g, &format!("hotcue_{k}_clear"))
                        .unwrap()
                        .target,
                );
            }
            for s in table::LOOP_NAMES {
                targets.push(
                    table::control(&g, &format!("beatloop_{s}_toggle"))
                        .unwrap()
                        .target,
                );
            }
            for (s, _) in table::ROLL_NAMES {
                targets.push(
                    table::control(&g, &format!("beatlooproll_{s}_activate"))
                        .unwrap()
                        .target,
                );
            }
        }
        for u in 1..=2 {
            for m in 1..=4 {
                targets.push(
                    table::control(
                        &format!("[EffectRack1_EffectUnit{u}]"),
                        &format!("group_[Channel{m}]_enable"),
                    )
                    .unwrap()
                    .target,
                );
            }
            for k in 1..=3 {
                targets.push(
                    table::control(&format!("[EffectRack1_EffectUnit{u}_Effect{k}]"), "enabled")
                        .unwrap()
                        .target,
                );
            }
            targets.push(
                table::control(
                    &format!("[EffectRack1_EffectUnit{u}_Effect1]"),
                    "effect_selector",
                )
                .unwrap()
                .target,
            );
        }
        targets.push(
            table::control("[Playlist]", "SelectNextPlaylist")
                .unwrap()
                .target,
        );
        targets.push(
            table::control("[Playlist]", "SelectPrevPlaylist")
                .unwrap()
                .target,
        );
        for t in targets {
            assert!(parse(&t).is_some(), "{t} is not a target of the app");
        }
    }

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
        // A 4-beat loop at 120 BPM from 10 s: 2 s long, 96 000 samples at 48 kHz × 2.
        sh.master.sample_rate.set(48_000);
        sh.deck_status[0].bpm.set(120.0);
        sh.deck_status[0].loop_in.set(10.0);
        sh.deck_status[0].loop_out.set(12.0);
        sh.deck_status[0].loop_active.set(true);
        assert_eq!(g("[Channel1]", "loop_start_position"), Some(960_000.0));
        assert_eq!(g("[Channel1]", "loop_end_position"), Some(1_152_000.0));
        assert_eq!(g("[Channel1]", "beatloop_4_enabled"), Some(1.0));
        assert_eq!(g("[Channel1]", "beatloop_8_enabled"), Some(0.0));
        assert_eq!(g("[Channel1]", "beatloop_0.5_enabled"), Some(0.0));
        sh.deck_status[0].beat_phase.set(0.1);
        assert_eq!(g("[Channel1]", "beat_active"), Some(1.0));
        sh.deck_status[0].beat_phase.set(0.6);
        assert_eq!(g("[Channel1]", "beat_active"), Some(0.0));
        // Effect units: assignment and slots.
        sh.fx[1].assign.set(0b0100);
        assert_eq!(
            g("[EffectRack1_EffectUnit2]", "group_[Channel3]_enable"),
            Some(1.0)
        );
        assert_eq!(
            g("[EffectRack1_EffectUnit2]", "group_[Channel1]_enable"),
            Some(0.0)
        );
        sh.fx[0].enabled.set(true);
        sh.fx[0].kind.set(core_audio::fx::FxKind::Reverb as u32);
        assert_eq!(g("[EffectRack1_EffectUnit1]", "enabled"), Some(1.0));
        assert_eq!(g("[EffectRack1_EffectUnit1_Effect2]", "enabled"), Some(1.0));
        assert_eq!(g("[EffectRack1_EffectUnit1_Effect1]", "enabled"), Some(0.0));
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
