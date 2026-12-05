//! Mix points for Automix.
//!
//! * [`audible_range`] – first and last audible moment of a track (silence at
//!   the start and the end is skipped).
//! * [`mix_points`] – mix-in and mix-out on bar starts of the beatgrid.
//!
//! A bar start is a beat whose index `k` (counted from the first downbeat at
//! `grid_offset`) satisfies `k % 4 == 0`.

/// Length of one level window in seconds.
const WINDOW_SEC: f64 = 0.05;

/// Default threshold: this many dB below the mean level of the track.
pub const AUDIBLE_DB: f32 = 40.0;

/// First and last audible moment in seconds.
///
/// The level is measured as mean power per 50 ms window. The reference is the
/// mean power of all windows that are not digital silence (above −70 dBFS);
/// a window counts as audible when it is less than `below_db` dB under that
/// mean. `None` for silent or empty signals.
pub fn audible_range(mono: &[f32], sample_rate: u32, below_db: f32) -> Option<(f64, f64)> {
    let sr = sample_rate.max(1) as f64;
    let w = ((sr * WINDOW_SEC) as usize).max(1);
    let power: Vec<f64> = mono
        .chunks(w)
        .map(|c| c.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>() / c.len() as f64)
        .collect();
    let floor = 1e-7; // −70 dBFS
    let (sum, n) = power
        .iter()
        .filter(|&&p| p > floor)
        .fold((0.0, 0usize), |(s, n), &p| (s + p, n + 1));
    if n == 0 {
        return None;
    }
    let mean = sum / n as f64;
    let threshold = mean * 10f64.powf(-(below_db.abs() as f64) / 10.0);
    let first = power.iter().position(|&p| p > threshold)?;
    let last = power.iter().rposition(|&p| p > threshold)?;
    let end = mono.len() as f64 / sr;
    Some((
        (first * w) as f64 / sr,
        (((last + 1) * w) as f64 / sr).min(end),
    ))
}

/// Mix-in and mix-out in seconds for a transition of `transition_beats`.
///
/// * Mix-in: the first bar start at or after the first audible moment.
/// * Mix-out: the last bar start from which the whole transition still ends
///   before the last audible moment.
///
/// Tracks that are too short for the transition get a mix-out on the last
/// bar start before the end (never before the mix-in). `None` without a tempo.
pub fn mix_points(
    bpm: f64,
    grid_offset: f64,
    audible: (f64, f64),
    transition_beats: u32,
) -> Option<(f64, f64)> {
    if bpm <= 0.0 || !bpm.is_finite() {
        return None;
    }
    const EPS: f64 = 1e-6;
    let beat = 60.0 / bpm;
    let bar = 4.0 * beat;
    let (first, last) = audible;
    let k_in = ((first - grid_offset) / bar - EPS).ceil();
    let mut mix_in = grid_offset + k_in * bar;
    if mix_in < 0.0 {
        mix_in += bar * (-mix_in / bar).ceil();
    }
    let len = transition_beats as f64 * beat;
    let k_out = ((last - len - grid_offset) / bar + EPS).floor();
    let mut mix_out = grid_offset + k_out * bar;
    if mix_out <= mix_in {
        // Too short for the whole transition: last bar start before the end.
        let k_last = ((last - grid_offset) / bar + EPS).floor() - 1.0;
        mix_out = (grid_offset + k_last * bar).max(mix_in);
    }
    Some((mix_in, mix_out))
}

/// [`mix_points`] on a (possibly variable) beatgrid: bar starts and the
/// transition length follow the local tempo. A constant grid gives exactly
/// the result of [`mix_points`].
pub fn mix_points_grid(
    grid: &crate::grid::BeatGrid,
    audible: (f64, f64),
    transition_beats: u32,
) -> Option<(f64, f64)> {
    if grid.is_empty() {
        return None;
    }
    if !grid.is_variable() {
        return mix_points(
            grid.main_bpm(),
            grid.first_downbeat(),
            audible,
            transition_beats,
        );
    }
    const EPS: f64 = 1e-6;
    let (first, last) = audible;
    let mut k_in = ((grid.beat_at(first) - EPS) / 4.0).ceil() * 4.0;
    while grid.time_at(k_in) < 0.0 {
        k_in += 4.0;
    }
    let mix_in = grid.time_at(k_in);
    let beats = transition_beats as f64;
    let mut k_out = ((grid.beat_at(last) - beats) / 4.0 + EPS).floor() * 4.0;
    for _ in 0..4 {
        if grid.time_at(k_out + beats) <= last + 1e-9 {
            break;
        }
        k_out -= 4.0;
    }
    let mut mix_out = grid.time_at(k_out);
    if mix_out <= mix_in {
        let k_last = (grid.beat_at(last) / 4.0 + EPS).floor() * 4.0 - 4.0;
        mix_out = grid.time_at(k_last).max(mix_in);
    }
    Some((mix_in, mix_out))
}

/// Is `t` (seconds) a bar start of the grid?
pub fn is_bar_start(t: f64, bpm: f64, grid_offset: f64) -> bool {
    let k = (t - grid_offset) * bpm / 60.0;
    let r = k.rem_euclid(4.0);
    r < 1e-6 || 4.0 - r < 1e-6
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::beat_pattern;

    /// 4 s silence, 40 s of beats at 120 BPM, 4 s silence.
    fn padded() -> (Vec<f32>, u32) {
        let sr = 22_050;
        let mut v = vec![0.0f32; 4 * sr as usize];
        v.extend(beat_pattern(120.0, 0.0, 40.0, sr, &[220.0, 277.0]));
        v.extend(vec![0.0f32; 4 * sr as usize]);
        (v, sr)
    }

    #[test]
    fn silence_at_start_and_end_is_skipped() {
        let (v, sr) = padded();
        let (a, b) = audible_range(&v, sr, AUDIBLE_DB).unwrap();
        assert!((a - 4.0).abs() < 0.06, "start {a}");
        assert!(b > 43.5 && b <= 44.06, "end {b}");
    }

    #[test]
    fn mix_points_lie_on_bars_inside_the_audible_part() {
        let (v, sr) = padded();
        let audible = audible_range(&v, sr, AUDIBLE_DB).unwrap();
        // Grid: the kicks start at 4.0 s, so a downbeat lies at 0.0 too.
        for beats in [8, 16, 32] {
            let (i, o) = mix_points(120.0, 0.0, audible, beats).unwrap();
            assert!(is_bar_start(i, 120.0, 0.0), "mix-in {i}");
            assert!(is_bar_start(o, 120.0, 0.0), "mix-out {o}");
            assert!(i >= audible.0 - 1e-9, "mix-in {i} before {}", audible.0);
            assert!(i - audible.0 < 2.0, "mix-in more than a bar late");
            let end = o + beats as f64 * 0.5;
            assert!(end <= audible.1 + 1e-9, "transition ends at {end}");
            assert!(audible.1 - end < 2.0, "mix-out more than a bar early");
        }
        // Grid with an offset: still on its own bars.
        let (i, o) = mix_points(120.0, 0.25, audible, 16).unwrap();
        assert!(is_bar_start(i, 120.0, 0.25) && is_bar_start(o, 120.0, 0.25));
    }

    #[test]
    fn variable_grid_mix_points_on_its_bars() {
        use crate::grid::{BeatGrid, GridMarker};
        // Constant grid: the same as before.
        let c = BeatGrid::constant(120.0, 0.0);
        assert_eq!(
            mix_points_grid(&c, (4.1, 190.0), 32),
            mix_points(120.0, 0.0, (4.1, 190.0), 32)
        );
        // 120 BPM, then 100 BPM from beat 64 (32 s).
        let g = BeatGrid::from_markers(vec![
            GridMarker {
                time: 0.0,
                beat: 0,
                bpm: 120.0,
            },
            GridMarker {
                time: 32.0,
                beat: 64,
                bpm: 100.0,
            },
        ]);
        let (i, o) = mix_points_grid(&g, (4.1, 150.0), 32).unwrap();
        assert!((i - 6.0).abs() < 1e-9, "mix-in {i}");
        assert_eq!((g.beat_at(o).round() as i64).rem_euclid(4), 0);
        assert!((g.beat_at(o) - g.beat_at(o).round()).abs() < 1e-9);
        // 32 beats at 100 BPM = 19.2 s still fit before 150 s.
        assert!(
            o + 19.2 <= 150.0 + 1e-9 && o + 19.2 > 150.0 - 2.4 - 1e-9,
            "mix-out {o}"
        );
    }

    #[test]
    fn short_tracks_and_missing_tempo() {
        assert!(mix_points(0.0, 0.0, (0.0, 60.0), 32).is_none());
        let (i, o) = mix_points(120.0, 0.0, (0.0, 10.0), 64).unwrap();
        assert!(o >= i && o < 10.0);
        assert!(audible_range(&[0.0; 1000], 1000, AUDIBLE_DB).is_none());
    }
}
