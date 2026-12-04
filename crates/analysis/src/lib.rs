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

pub mod bpm;
pub mod grid;
pub mod key;
pub mod loudness;
pub mod mixpoints;
pub mod stems;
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
    let bpm = detect_bpm(mono, sample_rate, opts);
    let key = detect_key(mono, sample_rate);
    AnalysisResult {
        bpm: bpm.map(|b| b.bpm).unwrap_or(0.0),
        grid_offset_sec: bpm.map(|b| b.first_beat_sec).unwrap_or(0.0),
        key,
        duration_sec: mono.len() as f64 / sample_rate.max(1) as f64,
        loudness_lufs: None,
        audible: mixpoints::audible_range(mono, sample_rate, mixpoints::AUDIBLE_DB),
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
