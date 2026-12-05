//! # analysis
//!
//! Offline audio analysis for CrateDeck. Everything in this crate is pure,
//! deterministic Rust without I/O so it can run on any background thread
//! (the app uses a `rayon` thread pool) and is easy to unit-test with
//! synthetic signals.
//!
//! * [`bpm`] – onset detection (spectral flux) + autocorrelation for the
//!   tempo, followed by a fine comb search that also yields the beatgrid
//!   phase (first downbeat).
//! * [`key`] – chromagram + Krumhansl–Kessler key profiles, Camelot notation.
//! * [`waveform`] – three-band (low/mid/high) waveform summaries for the
//!   scrolling detail view and the overview.
//! * [`stems`] – interface prepared for a future stem separator (ONNX).

pub mod beatgrid;
pub mod beattrack;
pub mod bpm;
pub mod grid;
pub mod key;
pub mod loudness;
pub mod mixpoints;
pub mod phrases;
pub mod stems;
pub mod vocals;
pub mod waveform;

pub use bpm::{detect_bpm, BpmOptions, BpmResult};
pub use key::{detect_key, key_sync_shift, KeySyncTarget, MusicalKey, PlayedKey};
pub use waveform::{WavePoint, WaveformData};

use serde::{Deserialize, Serialize};

/// Combined result of a full track analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AnalysisResult {
    /// Detected tempo in beats per minute (0.0 if no tempo was found).
    pub bpm: f64,
    /// Position of the first beat of the grid in seconds.
    pub grid_offset_sec: f64,
    /// Detected musical key.
    pub key: Option<MusicalKey>,
    /// Length of the analysed audio in seconds.
    pub duration_sec: f64,
    /// Integrated loudness (EBU R128) in LUFS, if measured.
    #[serde(default)]
    pub loudness_lufs: Option<f64>,
    /// First and last audible moment in seconds (silence skipped).
    #[serde(default)]
    pub audible: Option<(f64, f64)>,
    /// Variable beatgrid (markers) when the tempo changes inside the track;
    /// empty when the constant grid (`bpm`, `grid_offset_sec`) fits.
    #[serde(default)]
    pub grid: Vec<grid::GridMarker>,
    /// Phrases (intro, build-up, main, break, outro) on the grid.
    #[serde(default)]
    pub phrases: Vec<phrases::Phrase>,
    /// Small overview waveform (peaks 0..255, [`OVERVIEW_POINTS`] values).
    #[serde(default)]
    pub overview: Vec<u8>,
}

/// Number of points of the small overview waveform.
pub const OVERVIEW_POINTS: usize = 400;

/// A small overview waveform: the peak of each of `n` parts, 0..255
/// (square-root scaled so quiet parts stay visible).
pub fn overview_peaks(mono: &[f32], n: usize) -> Vec<u8> {
    if mono.is_empty() || n == 0 {
        return Vec::new();
    }
    let len = mono.len().div_ceil(n).max(1);
    mono.chunks(len)
        .map(|c| {
            let p = c.iter().fold(0.0f32, |m, v| m.max(v.abs())).min(1.0);
            (p.sqrt() * 255.0).round() as u8
        })
        .collect()
}

/// Mix an interleaved stereo buffer down to mono.
pub fn downmix_stereo(interleaved: &[f32]) -> Vec<f32> {
    interleaved
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| 0.5 * (f[0] + f[1]))
        .collect()
}

/// Run BPM, beatgrid and key detection on a mono signal.
pub fn analyze_mono(mono: &[f32], sample_rate: u32, opts: &BpmOptions) -> AnalysisResult {
    let env = bpm::onset_envelope(mono, sample_rate);
    let found = bpm::detect_bpm_from_envelope(&env, opts);
    let key = detect_key(mono, sample_rate);
    // Beat tracking: the constant grid is put onto the tracked beats, and a
    // variable grid is built when the tempo moves.
    let (offset, grid) = match found {
        Some(b) => {
            let (constant, var) =
                beattrack::analyse_grid(mono, sample_rate, &env, b.bpm, b.first_beat_sec);
            let off = constant
                .markers
                .first()
                .map(|m| m.time)
                .unwrap_or(b.first_beat_sec);
            (off, var.map(|g| g.markers).unwrap_or_default())
        }
        None => (0.0, Vec::new()),
    };
    AnalysisResult {
        bpm: found.map(|b| b.bpm).unwrap_or(0.0),
        grid_offset_sec: offset,
        key,
        duration_sec: mono.len() as f64 / sample_rate.max(1) as f64,
        loudness_lufs: None,
        audible: mixpoints::audible_range(mono, sample_rate, mixpoints::AUDIBLE_DB),
        phrases: match found {
            Some(_) if !grid.is_empty() => phrases::analyse(
                mono,
                sample_rate,
                &beatgrid::BeatGrid::from_markers(grid.clone()),
            ),
            Some(b) => phrases::analyse(
                mono,
                sample_rate,
                &beatgrid::BeatGrid::constant(b.bpm, offset),
            ),
            None => Vec::new(),
        },
        overview: overview_peaks(mono, OVERVIEW_POINTS),
        grid,
    }
}

/// Signal generators used by the unit tests (and by the demo tracks in the app).
pub mod synth {
    use std::f32::consts::TAU;

    /// A four-on-the-floor test pattern: kick on every beat, a hi-hat on the
    /// off-beat and an optional sustained chord. Returns mono samples.
    pub fn beat_pattern(
        bpm: f64,
        offset_sec: f64,
        seconds: f64,
        sample_rate: u32,
        chord_hz: &[f32],
    ) -> Vec<f32> {
        let sr = sample_rate as f64;
        let n = (seconds * sr) as usize;
        let beat = 60.0 / bpm;
        let mut out = vec![0.0f32; n];
        let mut noise = 0x1234_5678u32;
        for (i, s) in out.iter_mut().enumerate() {
            let t = i as f64 / sr;
            let mut v = 0.0f32;
            if t >= offset_sec {
                let tb = (t - offset_sec) % beat;
                // Kick: decaying sine sweep.
                if tb < 0.25 {
                    let env = (-tb * 18.0).exp() as f32;
                    let f = 50.0 + 90.0 * (-tb * 30.0).exp();
                    v += 0.9 * env * (TAU * f as f32 * tb as f32).sin();
                }
                // Hi-hat on the off-beat.
                let th = (t - offset_sec - beat / 2.0).rem_euclid(beat);
                if th < 0.05 {
                    noise ^= noise << 13;
                    noise ^= noise >> 17;
                    noise ^= noise << 5;
                    let r = (noise as f32 / u32::MAX as f32) * 2.0 - 1.0;
                    v += 0.25 * (-th * 90.0).exp() as f32 * r;
                }
            }
            for (k, &hz) in chord_hz.iter().enumerate() {
                v += 0.08 / (1.0 + k as f32 * 0.2) * (TAU * hz * t as f32).sin();
            }
            *s = v;
        }
        out
    }
}
