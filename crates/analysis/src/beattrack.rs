//! Beat tracking and the decision between a constant and a variable grid.
//!
//! 1. **Beat follower** – starting from the constant grid of the tempo
//!    analysis, every beat is looked for in a narrow window (±20 % of a
//!    beat) around where it is expected: the constant grid plus the timing
//!    deviation the previous beats showed (a running linear prediction). So
//!    the follower keeps up with a drummer who slowly speeds up or slows
//!    down, but it can never slip onto the off-beats or the snare – which a
//!    free beat tracker (dynamic programming after Ellis 2007, tried first)
//!    did on rock recordings in about one beat out of five.
//! 2. Every clearly audible beat is then refined on the waveform itself
//!    (steepest rise of the level in 1 ms steps).
//! 3. **Constant or variable** – if (almost) all clearly audible beats lie
//!    within ±15 ms of the constant grid, or of a constant grid with a
//!    slightly corrected tempo, the track keeps one marker (the normal case
//!    for electronic music and for music played to a click). Otherwise
//!    markers are set: each section is as long as possible while every
//!    beat in it stays within the tolerance of the straight line between
//!    its markers (at most about one marker per three bars).

use crate::beatgrid::{BeatGrid, GridMarker};
use crate::bpm::OnsetEnvelope;

/// Largest deviation of the beats from a constant grid that still counts
/// as constant (seconds).
pub const CONSTANT_TOLERANCE: f64 = 0.015;
/// Share of beats allowed outside the tolerance (fills, breaks).
const OUTLIERS: f64 = 0.02;

/// Onset strength for tracking: kick band first, some full band,
/// normalised to unit standard deviation.
fn strength(env: &OnsetEnvelope) -> Vec<f32> {
    let full_max = env.values.iter().cloned().fold(0.0f32, f32::max).max(1e-9);
    let low_max = env.low.iter().cloned().fold(0.0f32, f32::max);
    let s: Vec<f32> = if low_max > 1e-6 && env.low.len() == env.values.len() {
        env.low
            .iter()
            .zip(&env.values)
            .map(|(l, f)| 0.5 * l / low_max + f / full_max)
            .collect()
    } else {
        env.values.iter().map(|f| f / full_max).collect()
    };
    let n = s.len().max(1) as f32;
    let mean = s.iter().sum::<f32>() / n;
    let sd = (s.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / n).sqrt();
    if sd <= 1e-9 {
        return s;
    }
    s.into_iter().map(|x| x / sd).collect()
}

/// Pulse clarity around time `c` (0..1): the best normalised
/// autocorrelation of the onset strength over ±4 beats at a lag of one beat
/// (±6 % so a tempo change keeps its pulse).
fn pulse_clarity(s: &[f32], env: &OnsetEnvelope, c: f64, p: f64) -> f64 {
    let fr = env.frame_rate;
    let mid = ((c - env.time_offset) * fr).round() as i64;
    let half = (4.0 * p * fr).round() as i64;
    let (a, b) = ((mid - half).max(0) as usize, (mid + half).max(0) as usize);
    let lag0 = p * fr;
    let mut best = 0.0f64;
    for f in [0.94, 0.97, 1.0, 1.03, 1.06] {
        let lag = (lag0 * f).round() as usize;
        if lag == 0 || b + lag >= s.len() || a >= b {
            continue;
        }
        let n = (b - a) as f64;
        let mx = s[a..b].iter().map(|x| *x as f64).sum::<f64>() / n;
        let my = s[a + lag..b + lag].iter().map(|x| *x as f64).sum::<f64>() / n;
        let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
        for t in a..b {
            let x = s[t] as f64 - mx;
            let y = s[t + lag] as f64 - my;
            sxy += x * y;
            sxx += x * x;
            syy += y * y;
        }
        if sxx > 1e-12 && syy > 1e-12 {
            best = best.max(sxy / (sxx * syy).sqrt());
        }
    }
    ((best - 0.1) / 0.4).clamp(0.0, 1.0)
}

/// Least-squares line `y = a + b·x` through points (x, y).
fn line(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    let n = points.len() as f64;
    if n < 2.0 {
        return None;
    }
    let (mx, my) = points
        .iter()
        .fold((0.0, 0.0), |(a, b), p| (a + p.0 / n, b + p.1 / n));
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (x, y) in points {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx) * (x - mx);
    }
    if sxx <= 1e-12 {
        return Some((my, 0.0));
    }
    let b = sxy / sxx;
    Some((my - b * mx, b))
}

/// Follow the beats along `grid` over `duration` seconds. Returns the beat
/// times (with their onset strength) and their beat numbers on `grid`.
///
/// For every beat `k` the deviation `d_k` from the grid is chosen from a
/// range of less than half a beat either way. The chosen path is the one
/// with the largest onset strength at the beats, minus a cost for every
/// millisecond the deviation changes from one beat to the next (Viterbi).
/// A slow drift costs little and is followed; slipping by half a beat
/// would need strong evidence over many beats, and slipping by a whole
/// beat is impossible (the numbering always stays the grid's).
pub fn follow_beats(
    env: &OnsetEnvelope,
    grid: &BeatGrid,
    duration: f64,
) -> (Vec<(f64, f32)>, Vec<i64>) {
    /// Deviation step (s): deviations and drifts are multiples of it.
    const STEP: f64 = 0.004;
    /// Largest drift per beat (steps): ±32 ms per beat ≈ ±6 % at 120 BPM.
    const V_SPAN: i64 = 8;
    /// Largest change of the drift from one beat to the next (steps).
    const V_REACH: i64 = 6;
    /// Cost per millisecond of change of the drift (a tempo change).
    const TEMPO_COST: f64 = 0.15;
    /// Largest distance from the grid (s).
    const DEV_MAX: f64 = 1.6;
    let s = strength(env);
    if s.len() < 16 || grid.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let fr = env.frame_rate;
    let at = |t: f64| -> f64 {
        // Onset strength at a time (linear between frames, clipped).
        let x = (t - env.time_offset) * fr;
        if x < 0.0 || x >= (s.len() - 1) as f64 {
            return 0.0;
        }
        let i = x.floor() as usize;
        let f = x - i as f64;
        (s[i] as f64 * (1.0 - f) + s[i + 1] as f64 * f).clamp(0.0, 6.0)
    };
    let k0 = (grid.beat_at(0.0) + 1e-9).ceil() as i64;
    let k1 = (grid.beat_at(duration) - 1e-9).floor() as i64;
    if k1 - k0 < 8 {
        return (Vec::new(), Vec::new());
    }
    let p = grid.beat_len_at(grid.time_at(k0 as f64));
    // State = (deviation d, drift v per beat); d' = d + v'.
    let d_span = (DEV_MAX.max(0.45 * p) / STEP).floor() as i64;
    let nd = (2 * d_span + 1) as usize;
    let nv = (2 * V_SPAN + 1) as usize;
    let n_s = nd * nv;
    let n_k = (k1 - k0 + 1) as usize;
    let dev = |dj: usize| (dj as i64 - d_span) as f64 * STEP;
    // How clearly the music pulses around each beat (0..1): the evidence of
    // a beat counts by that, so in an intro without drums (guitar, voice)
    // the path keeps its tempo instead of following loose onsets.
    let clarity: Vec<f64> = (0..n_k)
        .map(|i| pulse_clarity(&s, env, grid.time_at((k0 + i as i64) as f64), p))
        .collect();
    let mut score = vec![f64::MIN; n_s];
    let mut back = vec![0u8; n_k * n_s];
    // First beat: observation, a slight preference for the grid and for
    // no drift.
    let c0 = grid.time_at(k0 as f64);
    for dj in 0..nd {
        let o = clarity[0] * at(c0 + dev(dj)) - 0.5 * (dev(dj) / p).abs();
        for vj in 0..nv {
            score[dj * nv + vj] = o - 0.02 * (vj as i64 - V_SPAN).abs() as f64;
        }
    }
    let mut next = vec![f64::MIN; n_s];
    let step_ms = STEP * 1000.0;
    #[allow(clippy::needless_range_loop)] // i indexes clarity, back and the grid
    for i in 1..n_k {
        let c = grid.time_at((k0 + i as i64) as f64);
        for dj in 0..nd {
            let o = clarity[i] * at(c + dev(dj));
            for vj in 0..nv {
                let v = vj as i64 - V_SPAN;
                // Previous deviation: d = d' − v.
                let pd = dj as i64 - v;
                let idx = i * n_s + dj * nv + vj;
                if pd < 0 || pd >= nd as i64 {
                    next[dj * nv + vj] = f64::MIN;
                    back[idx] = vj as u8;
                    continue;
                }
                let base = pd as usize * nv;
                let lo = (vj as i64 - V_REACH).max(0) as usize;
                let hi = ((vj as i64 + V_REACH) as usize).min(nv - 1);
                let mut best = f64::MIN;
                let mut arg = vj;
                for pv in lo..=hi {
                    let sc = score[base + pv];
                    if sc == f64::MIN {
                        continue;
                    }
                    let val = sc - TEMPO_COST * (pv as f64 - vj as f64).abs() * step_ms;
                    if val > best {
                        best = val;
                        arg = pv;
                    }
                }
                next[dj * nv + vj] = if best == f64::MIN { f64::MIN } else { best + o };
                back[idx] = arg as u8;
            }
        }
        std::mem::swap(&mut score, &mut next);
    }
    // Backtrack.
    let mut st = (0..n_s)
        .max_by(|a, b| score[*a].total_cmp(&score[*b]))
        .unwrap_or(n_s / 2);
    let mut devs = vec![0.0f64; n_k];
    for i in (0..n_k).rev() {
        let (dj, vj) = (st / nv, st % nv);
        devs[i] = dev(dj);
        if i > 0 {
            let pv = back[i * n_s + st] as usize;
            let pd = (dj as i64 - (vj as i64 - V_SPAN)).clamp(0, nd as i64 - 1) as usize;
            st = pd * nv + pv;
        }
    }
    let mut beats = Vec::with_capacity(n_k);
    let mut ks = Vec::with_capacity(n_k);
    for (i, d) in devs.into_iter().enumerate() {
        let k = k0 + i as i64;
        let t = grid.time_at(k as f64) + d;
        // Strength: the peak of the envelope within ±1 frame.
        let st = [-1.0, 0.0, 1.0]
            .iter()
            .map(|o| at(t + o / fr))
            .fold(0.0f64, f64::max);
        beats.push((t, st as f32));
        ks.push(k);
    }
    (beats, ks)
}

/// The `q` quantile (0..1) of absolute values.
fn quantile(mut v: Vec<f64>, q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    let i = ((v.len() - 1) as f64 * q).round() as usize;
    v[i]
}

/// Deviation of the confident beats from a grid (the `1 − OUTLIERS` quantile).
pub fn grid_error(grid: &BeatGrid, beats: &[(f64, f32)]) -> f64 {
    let conf = confident(beats);
    let dev: Vec<f64> = beats
        .iter()
        .filter(|b| b.1 >= conf)
        .map(|(t, _)| (t - grid.nearest_beat_time(*t)).abs())
        .collect();
    quantile(dev, 1.0 - OUTLIERS)
}

/// Strength from which a beat counts as clearly audible.
fn confident(beats: &[(f64, f32)]) -> f32 {
    let mut s: Vec<f64> = beats.iter().map(|b| b.1 as f64).collect();
    if s.is_empty() {
        return 0.0;
    }
    s.sort_by(f64::total_cmp);
    (s[s.len() / 2] * 0.5) as f32
}

/// A constant grid fitted to the numbered beats (least squares, then twice
/// more without the outliers): corrects a tempo that is a hair off.
pub fn refit_constant(beats: &[(f64, f32)], ks: &[i64]) -> Option<BeatGrid> {
    let conf = confident(beats);
    let mut pts: Vec<(f64, f64)> = beats
        .iter()
        .zip(ks)
        .filter(|(b, _)| b.1 >= conf)
        .map(|(b, k)| (*k as f64, b.0))
        .collect();
    for _ in 0..2 {
        let (a, b) = line(&pts)?;
        let mut res: Vec<f64> = pts.iter().map(|(k, t)| (t - (a + b * k)).abs()).collect();
        res.sort_by(f64::total_cmp);
        let cut = (res[res.len() / 2] * 4.0).max(0.004);
        pts.retain(|(k, t)| (t - (a + b * k)).abs() <= cut);
    }
    let (a, b) = line(&pts)?;
    if b <= 0.0 {
        return None;
    }
    let bpm = ((60.0 / b) * 100.0).round() / 100.0;
    // Beat 0 lies at `a` (the numbering stays).
    Some(BeatGrid::constant(bpm, a))
}

/// A variable grid for the numbered `beats`, or `None` when the constant
/// grid fits within ±15 ms (or nothing clearly better is found).
pub fn fit_grid(beats: &[(f64, f32)], ks: &[i64], constant: &BeatGrid) -> Option<BeatGrid> {
    if beats.len() < 16 || constant.is_empty() {
        return None;
    }
    let err_const = grid_error(constant, beats);
    if err_const <= CONSTANT_TOLERANCE {
        return None;
    }
    let conf = confident(beats);
    // Only clearly audible beats carry markers.
    let (sel_beats, sel_ks): (Vec<(f64, f32)>, Vec<i64>) = beats
        .iter()
        .zip(ks)
        .filter(|(b, _)| b.1 >= conf)
        .map(|(b, k)| (*b, *k))
        .unzip();
    if sel_ks.len() < 8 {
        return None;
    }
    // Tightest tolerance that keeps the number of markers sensible (at most
    // one per three bars); a track that needs more gets the coarser grid.
    let bars = (sel_ks[sel_ks.len() - 1] - sel_ks[0]) as usize / 4;
    let mut chosen: Option<(BeatGrid, f64)> = None;
    for eps in [0.010, 0.015, 0.025] {
        let Some(g) = segment(&sel_beats, &sel_ks, conf, eps) else {
            continue;
        };
        let err = grid_error(&g, beats);
        let ok = g.markers.len() <= (bars / 3).max(2);
        chosen = Some((g, err));
        if ok {
            break;
        }
    }
    let (g, err) = chosen?;
    // Only worth it if it fits clearly better than the constant grid.
    (err < err_const * 0.8 && err <= 0.03 && g.is_variable()).then_some(g)
}

/// Greedy segmentation with tolerance `eps` (longest sections first).
fn segment(beats: &[(f64, f32)], ks: &[i64], conf: f32, eps: f64) -> Option<BeatGrid> {
    // Cut points: every beat from the first bar start on (a tempo change
    // need not fall on a bar start).
    let first = (0..ks.len())
        .find(|&j| ks[j].rem_euclid(4) == 0)
        .unwrap_or(0);
    let cands: Vec<usize> = (first..ks.len()).collect();
    if cands.len() < 2 {
        return None;
    }
    let fits = |a: usize, b: usize| {
        let (ka, ta) = (ks[a], beats[a].0);
        let slope = (beats[b].0 - ta) / (ks[b] - ka) as f64;
        (a..=b)
            .filter(|&j| beats[j].1 >= conf)
            .all(|j| (ta + (ks[j] - ka) as f64 * slope - beats[j].0).abs() <= eps)
    };
    let mut cuts = vec![cands[0]];
    let mut s = 0usize;
    while s + 1 < cands.len() {
        let mut end = s + 1;
        let mut fails = 0;
        for e in s + 1..cands.len() {
            if fits(cands[s], cands[e]) {
                end = e;
                fails = 0;
            } else {
                fails += 1;
                if fails >= 4 {
                    break;
                }
            }
        }
        cuts.push(cands[end]);
        s = end;
    }
    let mut markers: Vec<GridMarker> = cuts
        .iter()
        .map(|&j| GridMarker {
            time: beats[j].0,
            beat: ks[j],
            bpm: 0.0,
        })
        .collect();
    // Tempo of each section; the last one carries on with its own.
    for i in 0..markers.len() {
        let (a, b) = if i + 1 < markers.len() {
            (markers[i], markers[i + 1])
        } else {
            (markers[i - 1], markers[i])
        };
        markers[i].bpm = (b.beat - a.beat) as f64 * 60.0 / (b.time - a.time);
    }
    // Merge neighbours with (almost) the same tempo.
    let mut merged: Vec<GridMarker> = Vec::with_capacity(markers.len());
    for m in markers {
        if let (Some(prev), true) = (merged.last(), merged.len() >= 2) {
            let pp = merged[merged.len() - 2];
            let t1 = (prev.beat - pp.beat) as f64 * 60.0 / (prev.time - pp.time);
            let t2 = (m.beat - prev.beat) as f64 * 60.0 / (m.time - prev.time);
            let ja = ks.iter().position(|&x| x == pp.beat);
            let jb = ks.iter().position(|&x| x == m.beat);
            if (t1 - t2).abs() / t1 < 0.0005 && ja.zip(jb).is_some_and(|(a, b)| fits(a, b)) {
                merged.pop();
            }
        }
        merged.push(m);
    }
    Some(BeatGrid::from_markers(merged))
}

/// Move every clearly audible beat onto the steepest rise of the signal's
/// level nearby (1 ms steps). The onset envelope uses 1024-sample windows,
/// which places onsets 8–15 ms early; this takes the time from the waveform
/// itself.
pub fn refine_onsets(mono: &[f32], sample_rate: u32, beats: &mut [(f64, f32)]) {
    let sr = sample_rate.max(1) as f64;
    let hop = (sr / 1000.0).round().max(1.0) as usize;
    let win = hop * 2;
    if mono.len() < win * 4 {
        return;
    }
    let frames = (mono.len() - win) / hop;
    let rms: Vec<f32> = (0..frames)
        .map(|m| {
            let s = &mono[m * hop..m * hop + win];
            (s.iter().map(|x| x * x).sum::<f32>() / win as f32).sqrt()
        })
        .collect();
    let conf = confident(beats);
    for b in beats.iter_mut().filter(|b| b.1 >= conf) {
        let lo = ((b.0 - 0.02) * sr / hop as f64).floor().max(1.0) as usize;
        let hi = (((b.0 + 0.04) * sr / hop as f64).ceil() as usize).min(frames.saturating_sub(2));
        if lo >= hi {
            continue;
        }
        let best = (lo..=hi).max_by(|a, c| {
            let da = rms[a + 1] - rms[a - 1];
            let dc = rms[c + 1] - rms[c - 1];
            da.total_cmp(&dc)
        });
        if let Some(m) = best {
            if rms[m + 1] - rms[m - 1] > 0.0 {
                b.0 = (m * hop) as f64 / sr + hop as f64 / sr;
            }
        }
    }
}

/// The constant grid moved onto the beats (median offset, at most ±40 ms),
/// so its phase comes from the waveform as well.
pub fn calibrate(constant: &BeatGrid, beats: &[(f64, f32)]) -> BeatGrid {
    let Some(m) = constant.markers.first() else {
        return constant.clone();
    };
    let conf = confident(beats);
    let mut d: Vec<f64> = beats
        .iter()
        .filter(|b| b.1 >= conf)
        .map(|(t, _)| t - constant.nearest_beat_time(*t))
        .collect();
    if d.len() < 8 {
        return constant.clone();
    }
    d.sort_by(f64::total_cmp);
    let med = d[d.len() / 2];
    if med.abs() > 0.04 {
        return constant.clone();
    }
    BeatGrid::constant(m.bpm, m.time - m.beat as f64 * 60.0 / m.bpm + med)
}

/// The beats the grid analysis works with: followed along `grid`, moved by
/// one common offset measured on the waveform (the envelope places onsets
/// a little early; single beats in a dense mix would jump onto guitars or
/// cymbals, so their median is used). Returns beats and beat numbers.
pub fn analysis_beats(
    mono: &[f32],
    sample_rate: u32,
    env: &OnsetEnvelope,
    grid: &BeatGrid,
) -> (Vec<(f64, f32)>, Vec<i64>) {
    let duration = mono.len() as f64 / sample_rate.max(1) as f64;
    let (mut beats, ks) = follow_beats(env, grid, duration);
    if beats.len() < 16 {
        return (beats, ks);
    }
    let mut refined = beats.clone();
    refine_onsets(mono, sample_rate, &mut refined);
    let conf = confident(&beats);
    let mut shift: Vec<f64> = beats
        .iter()
        .zip(&refined)
        .filter(|(b, _)| b.1 >= conf)
        .map(|(a, b)| b.0 - a.0)
        .collect();
    if !shift.is_empty() {
        shift.sort_by(f64::total_cmp);
        let med = shift[shift.len() / 2];
        for b in beats.iter_mut() {
            b.0 += med;
        }
    }
    (beats, ks)
}

/// Grid analysis after the tempo is known: follow the beats, refine them
/// on the waveform, put the constant grid onto them (correcting its tempo
/// if that is enough) and, if no constant grid fits within ±15 ms, build a
/// variable grid. Returns (constant, variable).
pub fn analyse_grid(
    mono: &[f32],
    sample_rate: u32,
    env: &OnsetEnvelope,
    bpm: f64,
    first_beat: f64,
) -> (BeatGrid, Option<BeatGrid>) {
    let constant = BeatGrid::constant(bpm, first_beat);
    let (beats, ks) = analysis_beats(mono, sample_rate, env, &constant);
    if beats.len() < 16 {
        return (constant, None);
    }
    let constant = calibrate(&constant, &beats);
    if grid_error(&constant, &beats) <= CONSTANT_TOLERANCE {
        return (constant, None);
    }
    if let Some(c2) = refit_constant(&beats, &ks) {
        if grid_error(&c2, &beats) <= CONSTANT_TOLERANCE {
            return (c2, None);
        }
    }
    let var = fit_grid(&beats, &ks, &constant);
    (constant, var)
}

#[cfg(test)]
mod tests_support {
    use super::*;
    use crate::bpm::{detect_bpm_from_envelope, onset_envelope, BpmOptions};
    use std::f32::consts::TAU;

    /// A drum pattern at the given beat times: kick on 1 and 3, snare on 2
    /// and 4, a quiet hi-hat on the eighths.
    pub fn render(beats: &[f64], secs: f64, sr: u32) -> Vec<f32> {
        let n = (secs * sr as f64) as usize;
        let mut out = vec![0.0f32; n];
        let mut noise = 0x1234_5678u32;
        let mut rnd = move || {
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            (noise as f32 / u32::MAX as f32) * 2.0 - 1.0
        };
        for (j, &b) in beats.iter().enumerate() {
            let next = beats.get(j + 1).copied().unwrap_or(b + 0.5);
            let i0 = (b * sr as f64) as usize;
            let snare = j % 2 == 1;
            for i in 0..(0.25 * sr as f64) as usize {
                let t = i as f32 / sr as f32;
                if i0 + i >= n {
                    break;
                }
                out[i0 + i] += if snare {
                    // Snare: tone + noise.
                    let env = (-t * 25.0).exp();
                    0.5 * env * (TAU * 190.0 * t).sin() + 0.5 * env * rnd()
                } else {
                    // Kick: falling sine.
                    let env = (-t * 18.0).exp();
                    let f = 50.0 + 90.0 * (-t * 30.0).exp();
                    0.9 * env * (TAU * f * t).sin()
                };
            }
            for h in [b, (b + next) / 2.0] {
                let h0 = (h * sr as f64) as usize;
                for i in 0..(0.04 * sr as f64) as usize {
                    if h0 + i >= n {
                        break;
                    }
                    out[h0 + i] += 0.08 * (-(i as f32 / sr as f32) * 120.0).exp() * rnd();
                }
            }
        }
        out
    }

    /// Beat times for a tempo curve (integrated).
    pub fn beat_times(start: f64, secs: f64, bpm: impl Fn(f64) -> f64) -> Vec<f64> {
        let mut v = Vec::new();
        let mut t = start;
        while t < secs - 0.3 {
            v.push(t);
            t += 60.0 / bpm(t);
        }
        v
    }

    pub fn analyse(beats: &[f64], secs: f64) -> (BeatGrid, Option<BeatGrid>) {
        let sr = 22_050;
        let mono = render(beats, secs, sr);
        let env = onset_envelope(&mono, sr);
        let r = detect_bpm_from_envelope(&env, &BpmOptions::default()).unwrap();
        analyse_grid(&mono, sr, &env, r.bpm, r.first_beat_sec)
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::*;

    #[test]
    fn steady_tempo_keeps_one_marker() {
        let beats = beat_times(0.3, 90.0, |_| 124.0);
        let (c, var) = analyse(&beats, 90.0);
        assert!(
            var.is_none(),
            "constant track got {:?}",
            var.map(|g| g.markers.len())
        );
        let worst = beats
            .iter()
            .skip(2)
            .map(|t| (t - c.nearest_beat_time(*t)).abs())
            .fold(0.0, f64::max);
        assert!(worst < 0.015, "constant grid off by {worst}");
    }

    #[test]
    fn slightly_wrong_tempo_is_corrected_not_made_variable() {
        // 123.96 BPM: the tempo search snaps to 124, the beats drift away
        // over the track – a corrected constant tempo fits, no markers.
        let beats = beat_times(0.3, 200.0, |_| 123.96);
        let (c, var) = analyse(&beats, 200.0);
        assert!(var.is_none(), "{:?}", var.map(|g| g.markers.len()));
        let worst = beats
            .iter()
            .skip(2)
            .map(|t| (t - c.nearest_beat_time(*t)).abs())
            .fold(0.0, f64::max);
        assert!(worst < 0.015, "corrected constant grid off by {worst}");
    }

    #[test]
    fn drifting_tempo_gets_a_variable_grid_that_hits_the_beats() {
        // 120 BPM ± 2 %, slowly (like a live drummer).
        let secs = 150.0;
        let beats = beat_times(0.4, secs, |t| {
            120.0 * (1.0 + 0.02 * (std::f64::consts::TAU * t / 45.0).sin())
        });
        let (c, var) = analyse(&beats, secs);
        let g = var.expect("variable grid");
        let worst_const = beats
            .iter()
            .map(|t| (t - c.nearest_beat_time(*t)).abs())
            .fold(0.0, f64::max);
        let worst = beats
            .iter()
            .skip(4)
            .map(|t| (t - g.nearest_beat_time(*t)).abs())
            .fold(0.0, f64::max);
        let bars = beats.len() / 4;
        eprintln!(
            "drift ±2 %: {} markers for {} bars, worst {:.1} ms (constant grid {:.1} ms)",
            g.markers.len(),
            bars,
            worst * 1000.0,
            worst_const * 1000.0
        );
        assert!(
            worst < 0.015,
            "variable grid off by {:.1} ms",
            worst * 1000.0
        );
        assert!(g.markers.len() <= bars / 3, "not a marker per bar");
        // Every beat still has its own number (no skipped or double beats).
        for w in beats.windows(2).skip(4) {
            let d = g.beat_at(w[1]) - g.beat_at(w[0]);
            assert!((d - 1.0).abs() < 0.05, "{d}");
        }
    }

    #[test]
    fn tempo_step_is_found() {
        // 118 BPM for 64 beats, then 124 BPM.
        let secs = 100.0;
        let switch = 0.5 + 64.0 * 60.0 / 118.0;
        let beats = beat_times(0.5, secs, |t| if t < switch - 0.01 { 118.0 } else { 124.0 });
        let (_, var) = analyse(&beats, secs);
        let g = var.expect("variable grid");
        assert!(
            g.markers.len() <= 4,
            "{} markers: {:?}",
            g.markers.len(),
            g.markers
        );
        assert!((g.bpm_at(10.0) - 118.0).abs() < 0.3, "{}", g.bpm_at(10.0));
        assert!((g.bpm_at(80.0) - 124.0).abs() < 0.3, "{}", g.bpm_at(80.0));
        for t in beats.iter().skip(4) {
            let off = t - g.nearest_beat_time(*t);
            assert!(
                off.abs() < 0.015,
                "beat at {t:.3} s off by {:.1} ms; markers {:?}",
                off * 1000.0,
                g.markers
            );
        }
    }
}
