//! The arithmetic of following a Link session: pure functions, no Link
//! library, tested on their own (`cargo test`) on every system.

use core_audio::clock::{phase_error, phase_in_quantum, smooth_tempo};

/// Tempo (BPM) a follower should play at: the session tempo (reached from
/// `current` by at most `max_bpm_per_s`) plus a correction that pulls the
/// phase error to zero in about half a second, limited to ±`max_frac` of
/// the session tempo.
pub fn follow_bpm(
    current: f64,
    session: f64,
    err_beats: f64,
    dt_secs: f64,
    max_bpm_per_s: f64,
    max_frac: f64,
) -> f64 {
    let base = smooth_tempo(current, session, dt_secs, max_bpm_per_s);
    // err_beats per 0.5 s = 120 · err BPM.
    let corr = (120.0 * err_beats).clamp(-session * max_frac, session * max_frac);
    base + corr
}

/// Phase error in beats from the master's position to the session's: how
/// far the master has to move forward (positive) or back to be in phase.
pub fn master_phase_error(master_beat: f64, session_beat: f64, quantum: f64) -> f64 {
    phase_error(
        phase_in_quantum(master_beat, quantum),
        phase_in_quantum(session_beat, quantum),
        quantum,
    )
}

/// Pitch fader position (−1..1) that makes a deck with the grid tempo
/// `grid_bpm` play at `target_bpm`, for a pitch range `range` (0.08 = ±8 %).
/// Clamped to the fader; `None` if the deck cannot be reached.
pub fn pitch_for(target_bpm: f64, grid_bpm: f64, range: f64) -> Option<f32> {
    if grid_bpm <= 0.0 || range <= 0.0 || target_bpm <= 0.0 {
        return None;
    }
    let p = (target_bpm / grid_bpm - 1.0) / range;
    Some(p.clamp(-1.0, 1.0) as f32)
}

/// Does the deck stay out of reach at this tempo (the fader would have to
/// go past its end)?
pub fn out_of_range(target_bpm: f64, grid_bpm: f64, range: f64) -> bool {
    grid_bpm > 0.0 && range > 0.0 && ((target_bpm / grid_bpm - 1.0) / range).abs() > 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phase_error_points_the_short_way_round_the_bar() {
        // Master at 3.9 in a 4-beat bar, session at 0.1: 0.2 beats ahead of the master.
        assert!((master_phase_error(3.9, 0.1, 4.0) - 0.2).abs() < 1e-9);
        assert!((master_phase_error(0.1, 3.9, 4.0) + 0.2).abs() < 1e-9);
        assert!(
            (master_phase_error(8.0, 12.0, 4.0)).abs() < 1e-9,
            "whole bars do not matter"
        );
    }

    #[test]
    fn following_moves_towards_the_session_without_jumps() {
        // Far away: at most 60 BPM per second.
        let b = follow_bpm(100.0, 130.0, 0.0, 0.01, 60.0, 0.06);
        assert!((b - 100.6).abs() < 1e-9);
        // In tempo, behind by 0.05 beats: speeds up by 6 BPM, capped at 6 % of 120.
        let b = follow_bpm(120.0, 120.0, 0.05, 0.01, 60.0, 0.06);
        assert!((b - 126.0).abs() < 1e-9);
        let b = follow_bpm(120.0, 120.0, 0.5, 0.01, 60.0, 0.06);
        assert!((b - 127.2).abs() < 1e-9, "capped: {b}");
        // Ahead: slows down.
        assert!(follow_bpm(120.0, 120.0, -0.02, 0.01, 60.0, 0.06) < 120.0);
    }

    #[test]
    fn a_follower_converges_on_tempo_and_phase() {
        // The session runs at 128 BPM; the deck starts at 120 BPM, 0.3 beats
        // off. Simulate the loop every 5 ms.
        let (session, dt) = (128.0, 0.005);
        let (mut bpm, mut master_beat, mut session_beat) = (120.0, 0.0, 0.3);
        for _ in 0..2400 {
            let err = master_phase_error(master_beat, session_beat, 4.0);
            bpm = follow_bpm(bpm, session, err, dt, 60.0, 0.06);
            master_beat += bpm / 60.0 * dt;
            session_beat += session / 60.0 * dt;
        }
        let err = master_phase_error(master_beat, session_beat, 4.0).abs();
        // After 12 s: error well below 1 ms (at 128 BPM 1 ms = 0.0021 beats).
        assert!(err * 60.0 / session * 1000.0 < 1.0, "{err} beats off");
        assert!((bpm - session).abs() < 0.1, "{bpm}");
    }

    #[test]
    fn the_pitch_fader_position_for_a_tempo() {
        // A 120 BPM track at ±8 %: 126 BPM is +5 % = 0.625 of the fader.
        assert!((pitch_for(126.0, 120.0, 0.08).unwrap() - 0.625).abs() < 1e-6);
        assert_eq!(pitch_for(120.0, 120.0, 0.08), Some(0.0));
        assert_eq!(
            pitch_for(150.0, 120.0, 0.08),
            Some(1.0),
            "clamped at the end"
        );
        assert!(out_of_range(150.0, 120.0, 0.08));
        assert!(!out_of_range(126.0, 120.0, 0.08));
        assert_eq!(pitch_for(120.0, 0.0, 0.08), None);
    }
}
