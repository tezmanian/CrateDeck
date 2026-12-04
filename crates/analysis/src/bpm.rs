//! Tempo (BPM) and beatgrid detection.
//!
//! Algorithm:
//! 1. **Onset envelope** – short-time Fourier transform (Hann, 1024 samples,
//!    hop ≈ 10 ms), log-compressed magnitudes, positive spectral flux, local
//!    mean removed and half-wave rectified.
//! 2. **Autocorrelation** of the envelope. Every candidate tempo inside the
//!    user's preferred octave (`min_bpm .. 2*min_bpm`) is scored with a small
//!    harmonic comb (`ac(L) + ½·ac(2L) + ¼·ac(4L)`), which resolves the
//!    classic double/half tempo ambiguity.
//! 3. **Fine comb search** – around the coarse winner the tempo is refined in
//!    0.01 BPM steps while searching the beat phase that best lines up with
//!    the onsets over the whole track. The winning phase is the beatgrid
//!    anchor (first beat).

use realfft::RealFftPlanner;
use serde::{Deserialize, Serialize};

const FFT_SIZE: usize = 1024;
/// Envelope frame rate in Hz (hop = sample_rate / ENVELOPE_RATE).
const ENVELOPE_RATE: f64 = 100.0;

/// Options for [`detect_bpm`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BpmOptions {
    /// Lower end of the preferred tempo octave. Results are folded into
    /// `min_bpm .. 2 * min_bpm`.
    pub min_bpm: f64,
    /// Snap to whole numbers when the result is within this distance.
    pub snap_to_integer: f64,
}

impl Default for BpmOptions {
    fn default() -> Self {
        Self {
            min_bpm: 75.0,
            snap_to_integer: 0.04,
        }
    }
}

/// Tempo and beatgrid anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BpmResult {
    /// Beats per minute.
    pub bpm: f64,
    /// Time of the first beat (0 ≤ t < one beat) in seconds.
    pub first_beat_sec: f64,
    /// Relative confidence of the result (0..1, larger is better).
    pub confidence: f32,
}

/// The onset strength envelope of a mono signal.
#[derive(Debug, Clone)]
pub struct OnsetEnvelope {
    /// One value per frame (full band).
    pub values: Vec<f32>,
    /// Low band (kick drum) onsets, used to anchor the beatgrid.
    pub low: Vec<f32>,
    /// Frames per second.
    pub frame_rate: f64,
    /// Time of frame 0 (centre of the first analysis window) in seconds.
    pub time_offset: f64,
}

impl OnsetEnvelope {
    /// Time in seconds of a (fractional) frame index.
    pub fn time_of(&self, frame: f64) -> f64 {
        self.time_offset + frame / self.frame_rate
    }
}

/// Compute the spectral-flux onset envelope.
pub fn onset_envelope(mono: &[f32], sample_rate: u32) -> OnsetEnvelope {
    let sr = sample_rate.max(1) as f64;
    let hop = (sr / ENVELOPE_RATE).round().max(1.0) as usize;
    let frame_rate = sr / hop as f64;
    let time_offset = (FFT_SIZE as f64 / 2.0) / sr;
    if mono.len() < FFT_SIZE {
        return OnsetEnvelope {
            values: Vec::new(),
            low: Vec::new(),
            frame_rate,
            time_offset,
        };
    }
    let frames = (mono.len() - FFT_SIZE) / hop + 1;
    let mut planner = RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);
    let window: Vec<f32> = (0..FFT_SIZE)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT_SIZE as f32).cos())
        .collect();
    let bins = FFT_SIZE / 2;
    // Bins below ~180 Hz form the "kick" band used to anchor the beatgrid.
    let low_bins = ((180.0 * FFT_SIZE as f64 / sr).ceil() as usize).clamp(2, bins);
    let mut prev = vec![0.0f32; bins];
    let mut cur = vec![0.0f32; bins];
    let mut input = fft.make_input_vec();
    let mut buf = fft.make_output_vec();
    let mut scratch = fft.make_scratch_vec();
    let mut flux = Vec::with_capacity(frames);
    let mut low_flux = Vec::with_capacity(frames);
    for f in 0..frames {
        let start = f * hop;
        for (i, c) in input.iter_mut().enumerate() {
            *c = mono[start + i] * window[i];
        }
        // Real-input FFT: half the work of a complex FFT.
        let _ = fft.process_with_scratch(&mut input, &mut buf, &mut scratch);
        let mut sum = 0.0f32;
        let mut low = 0.0f32;
        for k in 1..bins {
            let m = (1.0 + 100.0 * buf[k].norm()).ln();
            cur[k] = m;
            let d = m - prev[k];
            if d > 0.0 {
                sum += d;
                if k < low_bins {
                    low += d;
                }
            }
        }
        std::mem::swap(&mut prev, &mut cur);
        flux.push(if f == 0 { 0.0 } else { sum });
        low_flux.push(if f == 0 { 0.0 } else { low });
    }
    let half = (0.25 * frame_rate) as usize;
    OnsetEnvelope {
        values: detrend(&flux, half),
        low: detrend(&low_flux, half),
        frame_rate,
        time_offset,
    }
}

/// Remove the local mean (±`half` frames) and half-wave rectify.
fn detrend(flux: &[f32], half: usize) -> Vec<f32> {
    let mut prefix = vec![0.0f64; flux.len() + 1];
    for (i, v) in flux.iter().enumerate() {
        prefix[i + 1] = prefix[i] + *v as f64;
    }
    (0..flux.len())
        .map(|i| {
            let a = i.saturating_sub(half);
            let b = (i + half + 1).min(flux.len());
            let mean = (prefix[b] - prefix[a]) / (b - a) as f64;
            (flux[i] as f64 - mean).max(0.0) as f32
        })
        .collect()
}

fn interp(v: &[f32], x: f64) -> f32 {
    if x < 0.0 {
        return 0.0;
    }
    let i = x.floor() as usize;
    if i + 1 >= v.len() {
        return 0.0;
    }
    let frac = (x - i as f64) as f32;
    v[i] * (1.0 - frac) + v[i + 1] * frac
}

/// Score of a beat period/phase: mean envelope value on the comb positions.
fn comb_score(env: &[f32], period: f64, phase: f64) -> f32 {
    let mut sum = 0.0f32;
    let mut n = 0u32;
    let mut x = phase;
    let end = env.len() as f64 - 1.0;
    while x < end {
        sum += interp(env, x);
        n += 1;
        x += period;
    }
    if n == 0 {
        0.0
    } else {
        sum / n as f32
    }
}

/// Best phase (in frames, `0 ≤ phase < period`) and its score.
fn best_phase(env: &[f32], period: f64) -> (f64, f32) {
    let steps = (period * 2.0).ceil().max(1.0) as usize;
    let mut best = (0.0, f32::MIN);
    for s in 0..steps {
        let phase = s as f64 * period / steps as f64;
        let score = comb_score(env, period, phase);
        if score > best.1 {
            best = (phase, score);
        }
    }
    // Local refinement in 0.1 frame steps.
    let (p0, _) = best;
    for d in -5..=5 {
        let phase = (p0 + d as f64 * 0.1).rem_euclid(period);
        let score = comb_score(env, period, phase);
        if score > best.1 {
            best = (phase, score);
        }
    }
    best
}

/// Detect the tempo and beatgrid of a mono signal.
///
/// Returns `None` for silence, very short signals or signals without a
/// periodic pulse.
pub fn detect_bpm(mono: &[f32], sample_rate: u32, opts: &BpmOptions) -> Option<BpmResult> {
    let env = onset_envelope(mono, sample_rate);
    detect_bpm_from_envelope(&env, opts)
}

/// Same as [`detect_bpm`] but starting from an already computed envelope.
pub fn detect_bpm_from_envelope(env: &OnsetEnvelope, opts: &BpmOptions) -> Option<BpmResult> {
    let fr = env.frame_rate;
    let v = &env.values;
    if (v.len() as f64) < fr * 4.0 {
        return None;
    }
    let min_bpm = opts.min_bpm.clamp(30.0, 200.0);
    let max_bpm = min_bpm * 2.0;
    let lag_of = |bpm: f64| 60.0 * fr / bpm;
    let max_lag = (lag_of(min_bpm) * 4.0).ceil() as usize + 2;
    if max_lag >= v.len() {
        return None;
    }
    // Autocorrelation for integer lags.
    let n = v.len();
    let mut ac = vec![0.0f32; max_lag + 1];
    for (lag, a) in ac.iter_mut().enumerate().skip(1) {
        let mut s = 0.0f32;
        for i in 0..n - lag {
            s += v[i] * v[i + lag];
        }
        *a = s / (n - lag) as f32;
    }
    let energy: f32 = v.iter().map(|x| x * x).sum::<f32>() / n as f32;
    if energy <= 1e-12 {
        return None;
    }
    let ac_at = |lag: f64| interp(&ac, lag);
    // Coarse scan.
    let mut best_bpm = 0.0;
    let mut best_score = f32::MIN;
    let mut bpm = min_bpm;
    while bpm < max_bpm {
        let l = lag_of(bpm);
        let score = ac_at(l) + 0.5 * ac_at(2.0 * l) + 0.25 * ac_at(4.0 * l);
        if score > best_score {
            best_score = score;
            best_bpm = bpm;
        }
        bpm += 0.05;
    }
    if best_score <= 0.0 {
        return None;
    }
    // Fine search: tempo ±0.6 BPM in 0.01 steps, with phase alignment.
    let mut best = (best_bpm, 0.0f64, f32::MIN);
    let mut b = best_bpm - 0.6;
    while b <= best_bpm + 0.6 {
        let (phase, score) = best_phase(v, lag_of(b));
        if score > best.2 {
            best = (b, phase, score);
        }
        b += 0.01;
    }
    let mut bpm = (best.0 * 100.0).round() / 100.0;
    if (bpm - bpm.round()).abs() <= opts.snap_to_integer {
        bpm = bpm.round();
    }
    // Anchor the grid on the kick drum: low-band onsets dominate, the full
    // band breaks ties when there is no bass.
    let low_max = env.low.iter().cloned().fold(0.0f32, f32::max);
    let full_max = v.iter().cloned().fold(0.0f32, f32::max).max(1e-9);
    let anchor: Vec<f32> = if low_max > 1e-6 {
        env.low
            .iter()
            .zip(v)
            .map(|(l, f)| l / low_max + 0.2 * f / full_max)
            .collect()
    } else {
        v.clone()
    };
    let phase = best_phase(&anchor, lag_of(bpm)).0;
    let beat_sec = 60.0 / bpm;
    let first = env.time_of(phase).rem_euclid(beat_sec);
    let mean: f32 = v.iter().sum::<f32>() / n as f32;
    let confidence = if mean > 0.0 {
        ((best.2 / mean - 1.0) / 4.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Some(BpmResult {
        bpm,
        first_beat_sec: first,
        confidence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::beat_pattern;

    fn check(bpm: f64, offset: f64, opts: BpmOptions, expect_bpm: f64) {
        let sr = 44_100;
        let sig = beat_pattern(bpm, offset, 40.0, sr, &[220.0, 277.18]);
        let r = detect_bpm(&sig, sr, &opts).expect("tempo found");
        assert!(
            (r.bpm - expect_bpm).abs() < 0.05,
            "expected {expect_bpm}, got {}",
            r.bpm
        );
        // When the tempo is folded (half time) any kick is a valid anchor, so
        // compare modulo the beat period of the generated signal.
        let beat = 60.0 / bpm;
        let expected_first = offset.rem_euclid(beat);
        let mut err = (r.first_beat_sec.rem_euclid(beat) - expected_first).abs();
        err = err.min(beat - err);
        assert!(err < 0.02, "beat phase off by {err} s");
    }

    #[test]
    fn detects_128_bpm_house_pattern() {
        check(128.0, 0.31, BpmOptions::default(), 128.0);
    }

    #[test]
    fn detects_100_bpm() {
        check(100.0, 0.05, BpmOptions::default(), 100.0);
    }

    #[test]
    fn detects_fractional_tempo() {
        check(123.5, 0.2, BpmOptions::default(), 123.5);
    }

    #[test]
    fn folds_into_preferred_range() {
        // 174 BPM drum & bass shows up as 87 with the default range…
        check(174.0, 0.1, BpmOptions::default(), 87.0);
        // …and as 174 when the range starts at 90.
        let opts = BpmOptions {
            min_bpm: 90.0,
            ..Default::default()
        };
        check(174.0, 0.1, opts, 174.0);
    }

    #[test]
    fn silence_has_no_tempo() {
        let sig = vec![0.0f32; 44_100 * 10];
        assert!(detect_bpm(&sig, 44_100, &BpmOptions::default()).is_none());
    }

    #[test]
    fn too_short_has_no_tempo() {
        let sig = beat_pattern(120.0, 0.0, 2.0, 44_100, &[]);
        assert!(detect_bpm(&sig, 44_100, &BpmOptions::default()).is_none());
    }
}
