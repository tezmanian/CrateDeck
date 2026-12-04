//! Three-band waveform summaries.
//!
//! The track is split into low (< 200 Hz), mid and high (> 2.5 kHz) bands
//! with simple one-pole/biquad filters. For every bucket (≈150 per second)
//! the peak of each band and of the full signal is stored as a byte, which
//! keeps a six-minute track at ~200 kB – small enough to render every frame.

use serde::{Deserialize, Serialize};

/// Buckets per second of audio for the detail waveform.
pub const POINTS_PER_SECOND: f64 = 150.0;

/// One waveform bucket. Values are linear peaks scaled to 0..=255.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WavePoint {
    /// Peak of the full-band signal.
    pub peak: u8,
    /// Peak of the low band.
    pub low: u8,
    /// Peak of the mid band.
    pub mid: u8,
    /// Peak of the high band.
    pub high: u8,
}

/// A waveform summary of a whole track.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WaveformData {
    /// Buckets per second.
    pub points_per_sec: f64,
    /// The buckets.
    pub points: Vec<WavePoint>,
    /// Largest full-band peak (0..=255), useful for auto-gain display.
    pub max_peak: u8,
}

/// Transposed direct-form-II biquad used for the band split.
#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn lowpass(fc: f32, sr: f32) -> Self {
        let w = std::f32::consts::TAU * fc / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - c) / 2.0 / a0,
            b1: (1.0 - c) / a0,
            b2: (1.0 - c) / 2.0 / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha) / a0,
            ..Default::default()
        }
    }
    fn highpass(fc: f32, sr: f32) -> Self {
        let w = std::f32::consts::TAU * fc / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 + c) / 2.0 / a0,
            b1: -(1.0 + c) / a0,
            b2: (1.0 + c) / 2.0 / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha) / a0,
            ..Default::default()
        }
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl WaveformData {
    /// Compute the waveform from interleaved stereo samples.
    pub fn from_stereo(interleaved: &[f32], sample_rate: u32) -> Self {
        let sr = sample_rate.max(1) as f32;
        let hop = ((sample_rate as f64 / POINTS_PER_SECOND).round() as usize).max(1);
        let frames = interleaved.len() / 2;
        let (mut lp1, mut lp2) = (Biquad::lowpass(200.0, sr), Biquad::lowpass(200.0, sr));
        let (mut hp1, mut hp2) = (Biquad::highpass(2500.0, sr), Biquad::highpass(2500.0, sr));
        let mut points = Vec::with_capacity(frames / hop + 1);
        let (mut pk, mut lo, mut mi, mut hi) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut count = 0;
        let mut max_peak = 0u8;
        for f in 0..frames {
            let x = 0.5 * (interleaved[2 * f] + interleaved[2 * f + 1]);
            let l = lp2.process(lp1.process(x));
            let h = hp2.process(hp1.process(x));
            let m = x - l - h;
            pk = pk.max(x.abs());
            lo = lo.max(l.abs());
            mi = mi.max(m.abs());
            hi = hi.max(h.abs());
            count += 1;
            if count == hop {
                let p = WavePoint {
                    peak: to_u8(pk),
                    low: to_u8(lo),
                    mid: to_u8(mi),
                    high: to_u8(hi),
                };
                max_peak = max_peak.max(p.peak);
                points.push(p);
                pk = 0.0;
                lo = 0.0;
                mi = 0.0;
                hi = 0.0;
                count = 0;
            }
        }
        if count > 0 {
            points.push(WavePoint {
                peak: to_u8(pk),
                low: to_u8(lo),
                mid: to_u8(mi),
                high: to_u8(hi),
            });
        }
        Self {
            points_per_sec: sample_rate as f64 / hop as f64,
            points,
            max_peak,
        }
    }

    /// Duration covered by the waveform in seconds.
    pub fn duration_sec(&self) -> f64 {
        if self.points_per_sec <= 0.0 {
            0.0
        } else {
            self.points.len() as f64 / self.points_per_sec
        }
    }

    /// Maximum of every band over the bucket range `[from, to)`.
    pub fn range_max(&self, from: usize, to: usize) -> WavePoint {
        let to = to.min(self.points.len());
        let mut out = WavePoint::default();
        for p in self.points.get(from..to).unwrap_or(&[]) {
            out.peak = out.peak.max(p.peak);
            out.low = out.low.max(p.low);
            out.mid = out.mid.max(p.mid);
            out.high = out.high.max(p.high);
        }
        out
    }

    /// Reduce to `n` buckets (for the overview display).
    pub fn downsample(&self, n: usize) -> Vec<WavePoint> {
        if n == 0 || self.points.is_empty() {
            return Vec::new();
        }
        let len = self.points.len();
        (0..n)
            .map(|i| {
                let a = i * len / n;
                let b = ((i + 1) * len / n).max(a + 1);
                self.range_max(a, b)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn stereo_sine(hz: f32, secs: f32, sr: u32, amp: f32) -> Vec<f32> {
        let n = (secs * sr as f32) as usize;
        let mut v = Vec::with_capacity(n * 2);
        for i in 0..n {
            let s = amp * (TAU * hz * i as f32 / sr as f32).sin();
            v.push(s);
            v.push(s);
        }
        v
    }

    #[test]
    fn bass_lands_in_low_band() {
        let w = WaveformData::from_stereo(&stereo_sine(60.0, 2.0, 44_100, 0.8), 44_100);
        let p = w.range_max(50, 250);
        assert!(p.low > 150, "{p:?}");
        assert!(p.high < 20, "{p:?}");
    }

    #[test]
    fn treble_lands_in_high_band() {
        let w = WaveformData::from_stereo(&stereo_sine(8000.0, 2.0, 44_100, 0.8), 44_100);
        let p = w.range_max(50, 250);
        assert!(p.high > 150, "{p:?}");
        assert!(p.low < 20, "{p:?}");
    }

    #[test]
    fn resolution_and_downsampling() {
        let w = WaveformData::from_stereo(&stereo_sine(440.0, 3.0, 48_000, 0.5), 48_000);
        assert!((w.duration_sec() - 3.0).abs() < 0.02);
        let o = w.downsample(100);
        assert_eq!(o.len(), 100);
        assert!(o.iter().all(|p| p.peak > 120));
    }
}
