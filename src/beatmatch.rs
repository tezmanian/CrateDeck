//! Helpers for beatmatching by ear and hand: the phase of a deck against the
//! sync master, the BPM difference, and typing a target BPM.

use core_audio::Command;

use crate::app::CrateDeckApp;

/// Phase of `beat` against `reference` (both fractional beat indices) in
/// beats, −0.5 … +0.5: positive = this deck is ahead.
pub fn phase_offset(beat: f64, reference: f64) -> f64 {
    let d = (beat - reference).rem_euclid(1.0);
    if d >= 0.5 {
        d - 1.0
    } else {
        d
    }
}

/// Pitch fader value for `target` BPM of a track with `track_bpm` at the
/// pitch `range` (0.08 = ±8 %). `Err(Some(r))`: the range is too small,
/// `r` is the smallest range that reaches it; `Err(None)`: out of reach.
pub fn pitch_for_target(track_bpm: f64, target: f64, range: f32) -> Result<f32, Option<f32>> {
    if track_bpm <= 0.0 || target <= 0.0 {
        return Err(None);
    }
    let dev = (target / track_bpm - 1.0) as f32;
    if dev.abs() <= range + 1e-6 {
        return Ok((dev / range).clamp(-1.0, 1.0));
    }
    [0.16f32, 0.5]
        .into_iter()
        .find(|r| dev.abs() <= r + 1e-6 && *r > range)
        .map_or(Err(None), |r| Err(Some(r)))
}

impl CrateDeckApp {
    /// Deck to match against: the sync master, else the first other deck
    /// that plays.
    pub fn beat_reference(&self, d: usize) -> Option<usize> {
        let st = &self.engine.shared.deck_status;
        let count = self.cfg.decks();
        let ok = |o: usize| {
            o != d
                && self.decks[o]
                    .loaded
                    .as_ref()
                    .is_some_and(|l| !l.grid.is_empty())
        };
        (0..count)
            .find(|&o| ok(o) && st[o].leader.get())
            .or_else(|| (0..count).find(|&o| ok(o) && st[o].playing.get()))
    }

    /// Fractional beat index of deck `d` at its displayed position.
    pub fn beat_position(&self, d: usize) -> Option<f64> {
        let l = self.decks[d]
            .loaded
            .as_ref()
            .filter(|l| !l.grid.is_empty())?;
        Some(l.grid.beat_at(self.decks[d].disp_pos))
    }

    /// (phase in beats against the reference, reference deck), only while
    /// both play.
    pub fn phase_to_reference(&self, d: usize) -> Option<(f64, usize)> {
        let r = self.beat_reference(d)?;
        let st = &self.engine.shared.deck_status;
        if !st[d].playing.get() || !st[r].playing.get() {
            return None;
        }
        Some((
            phase_offset(self.beat_position(d)?, self.beat_position(r)?),
            r,
        ))
    }

    /// Effective BPM of deck `d` minus that of its reference.
    pub fn bpm_to_reference(&self, d: usize) -> Option<f64> {
        let r = self.beat_reference(d)?;
        let st = &self.engine.shared.deck_status;
        self.decks[d].loaded.as_ref()?;
        Some(st[d].bpm.get() - st[r].bpm.get())
    }

    /// Set the pitch so deck `d` plays at `target` BPM (SYNC goes off).
    /// `Err(Some(range))`: needs a larger pitch range first.
    pub fn set_target_bpm(&mut self, d: usize, target: f64) -> Result<(), Option<f32>> {
        // Local tempo of the track at the play position (variable grids).
        let pos = self.decks[d].disp_pos;
        let track_bpm = self.decks[d]
            .loaded
            .as_ref()
            .map(|l| l.grid.bpm_at(pos))
            .unwrap_or(0.0);
        let p = &self.engine.shared.decks[d];
        let v = pitch_for_target(track_bpm, target, p.pitch_range.get())?;
        if self.engine.shared.deck_status[d].sync.get() {
            self.engine.send(Command::SetSync { deck: d, on: false });
        }
        p.pitch.set(v);
        Ok(())
    }

    /// Switch the pitch range (keeping the tempo) and then set the target.
    pub fn set_target_bpm_with_range(&mut self, d: usize, target: f64, range: f32) {
        let p = &self.engine.shared.decks[d];
        let tempo = p.pitch.get() * p.pitch_range.get();
        p.pitch_range.set(range);
        p.pitch.set((tempo / range).clamp(-1.0, 1.0));
        let _ = self.set_target_bpm(d, target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_wraps_to_half_a_beat_either_way() {
        assert!((phase_offset(10.1, 10.0) - 0.1).abs() < 1e-9);
        assert!((phase_offset(9.9, 10.0) + 0.1).abs() < 1e-9);
        assert!(
            (phase_offset(13.05, 10.0) - 0.05).abs() < 1e-9,
            "whole beats ignored"
        );
        assert!((phase_offset(10.6, 10.0) + 0.4).abs() < 1e-9);
        assert_eq!(phase_offset(7.0, 3.0), 0.0);
    }

    #[test]
    fn target_bpm_and_range_hint() {
        // 86 → 96 BPM needs +11.63 %: too much for ±8 %, fine for ±16 %.
        assert_eq!(pitch_for_target(86.0, 96.0, 0.08), Err(Some(0.16)));
        let v = pitch_for_target(86.0, 96.0, 0.16).unwrap();
        assert!((86.0 * (1.0 + v as f64 * 0.16) - 96.0).abs() < 1e-3);
        // Small changes stay in ±8 %.
        let v = pitch_for_target(124.0, 125.5, 0.08).unwrap();
        assert!((124.0 * (1.0 + v as f64 * 0.08) - 125.5).abs() < 1e-3);
        // +30 % needs ±50 %, +80 % is out of reach.
        assert_eq!(pitch_for_target(100.0, 130.0, 0.08), Err(Some(0.5)));
        assert_eq!(pitch_for_target(100.0, 180.0, 0.5), Err(None));
        assert_eq!(pitch_for_target(0.0, 120.0, 0.08), Err(None));
    }
}
