//! Stem separation (vocals / drums / bass / melody).
//!
//! The built-in [`DspSeparator`] works without any AI model, so it builds
//! and runs everywhere. It combines three classic techniques on a short-time
//! Fourier transform (2048 samples, 50 % overlap, √Hann windows):
//!
//! * **Harmonic/percussive separation** (median filtering): energy that is
//!   steady over time is harmonic, energy that is spread over many
//!   frequencies at one instant is percussive → *drums*.
//! * **Frequency split** of the harmonic part below ~150 Hz → *bass*.
//! * **Centre extraction**: harmonic energy in the voice range that sits in
//!   the middle of the stereo image → *vocals*.
//! * Everything else is *melody/other*. It is not stored: playback computes
//!   it as `original − vocals − drums − bass`, so all stems together always
//!   reproduce the original exactly and memory stays at 3 extra buffers.
//!
//! Quality is that of classic DSP separation (good for kills and
//! acapella/instrumental effects, not studio-clean). The [`StemSeparator`]
//! trait lets an ML model (e.g. a Demucs ONNX export) replace it later.

use std::sync::atomic::{AtomicBool, Ordering};

use realfft::{num_complex::Complex32, RealFftPlanner};

/// Three stored stems as interleaved stereo `i16` (same length as the
/// track). The fourth stem ("melody") is the residual.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StemSet {
    /// Vocals.
    pub vocals: Vec<i16>,
    /// Drums.
    pub drums: Vec<i16>,
    /// Bass.
    pub bass: Vec<i16>,
}

/// A stem separator implementation.
pub trait StemSeparator: Send + Sync {
    /// Human readable name.
    fn name(&self) -> &str;
    /// Separate an interleaved stereo signal. `progress` receives 0..1.
    fn separate(
        &self,
        interleaved: &[f32],
        sample_rate: u32,
        progress: &dyn Fn(f32),
        cancel: &AtomicBool,
    ) -> Result<StemSet, String>;
}

/// Model-free DSP separator (see module docs).
#[derive(Debug, Default, Clone, Copy)]
pub struct DspSeparator;

const N: usize = 2048;
const HOP: usize = N / 2;
const BINS: usize = N / 2 + 1;
/// Time median length (frames) – must be odd.
const T_MED: usize = 9;
/// Frequency median length (bins) – must be odd.
const F_MED: usize = 9;

fn median(buf: &mut [f32]) -> f32 {
    let mid = buf.len() / 2;
    *buf.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1
}

fn ramp(x: f32, a: f32, b: f32) -> f32 {
    ((x - a) / (b - a)).clamp(0.0, 1.0)
}

struct Frame {
    l: Vec<Complex32>,
    r: Vec<Complex32>,
    mag: Vec<f32>,
}

impl StemSeparator for DspSeparator {
    fn name(&self) -> &str {
        "CrateDeck DSP"
    }

    fn separate(
        &self,
        interleaved: &[f32],
        sample_rate: u32,
        progress: &dyn Fn(f32),
        cancel: &AtomicBool,
    ) -> Result<StemSet, String> {
        let frames = interleaved.len() / 2;
        let sr = sample_rate.max(1) as f32;
        // Real-input FFTs (realfft): half the work of complex transforms.
        let mut planner = RealFftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(N);
        let inv = planner.plan_fft_inverse(N);
        let mut scratch =
            vec![Complex32::new(0.0, 0.0); fwd.get_scratch_len().max(inv.get_scratch_len())];
        let mut time = vec![0.0f32; N];
        // √Hann: analysis × synthesis = Hann, which sums to 1 at 50 % overlap.
        let win: Vec<f32> = (0..N)
            .map(|i| (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).sqrt())
            .collect();
        // Per-bin frequency weights.
        let hz = |k: usize| k as f32 * sr / N as f32;
        let w_bass: Vec<f32> = (0..BINS).map(|k| 1.0 - ramp(hz(k), 110.0, 200.0)).collect();
        let w_voice: Vec<f32> = (0..BINS)
            .map(|k| ramp(hz(k), 140.0, 280.0) * (1.0 - ramp(hz(k), 6_000.0, 11_000.0)))
            .collect();

        // Output accumulators (f32 for overlap-add, converted at the end).
        let mut out = [
            vec![0.0f32; frames * 2],
            vec![0.0f32; frames * 2],
            vec![0.0f32; frames * 2],
        ];
        // Frames start at -HOP so the first samples are fully covered.
        let total_frames = frames.div_ceil(HOP) + 2;
        let start = |f: usize| f as isize * HOP as isize - HOP as isize;
        let mut ring: std::collections::VecDeque<Frame> =
            std::collections::VecDeque::with_capacity(T_MED);
        let half_t = T_MED / 2;
        let mut buf = vec![Complex32::new(0.0, 0.0); BINS];
        let mut tmp_t = [0.0f32; T_MED];
        let mut tmp_f = [0.0f32; F_MED];
        let mut masks = vec![[0.0f32; 3]; BINS];

        let analyze = |f: usize,
                       time: &mut Vec<f32>,
                       buf: &mut Vec<Complex32>,
                       scratch: &mut Vec<Complex32>,
                       ch: usize|
         -> Vec<Complex32> {
            let s0 = start(f);
            for (i, c) in time.iter_mut().enumerate() {
                let idx = s0 + i as isize;
                let x = if idx >= 0 && (idx as usize) < frames {
                    interleaved[idx as usize * 2 + ch]
                } else {
                    0.0
                };
                *c = x * win[i];
            }
            let _ = fwd.process_with_scratch(time, buf, scratch);
            buf.clone()
        };

        // Process frame `f` once frames up to f + half_t are in the ring.
        for f in 0..total_frames + half_t {
            if cancel.load(Ordering::Relaxed) {
                return Err("abgebrochen".into());
            }
            if f < total_frames {
                let l = analyze(f, &mut time, &mut buf, &mut scratch, 0);
                let r = analyze(f, &mut time, &mut buf, &mut scratch, 1);
                let mag = l
                    .iter()
                    .zip(&r)
                    .map(|(a, b)| ((a + b) * 0.5).norm())
                    .collect();
                ring.push_back(Frame { l, r, mag });
            } else {
                // Pad the ring at the end with silent frames.
                ring.push_back(Frame {
                    l: vec![Complex32::new(0.0, 0.0); BINS],
                    r: vec![Complex32::new(0.0, 0.0); BINS],
                    mag: vec![0.0; BINS],
                });
            }
            if ring.len() > T_MED {
                ring.pop_front();
            }
            if f < half_t {
                continue;
            }
            let c = f - half_t; // centre frame index
            if c >= total_frames {
                break;
            }
            let ci = ring.len() - 1 - half_t;
            let cur = &ring[ci];
            for k in 0..BINS {
                // Harmonic estimate: median over time.
                let n = ring.len();
                for (j, t) in tmp_t.iter_mut().enumerate().take(n) {
                    *t = ring[j].mag[k];
                }
                let h = median(&mut tmp_t[..n]);
                // Percussive estimate: median over frequency.
                for (j, t) in tmp_f.iter_mut().enumerate() {
                    let kk = (k + j).saturating_sub(F_MED / 2).min(BINS - 1);
                    *t = cur.mag[kk];
                }
                let p = median(&mut tmp_f);
                let (h2, p2) = (h * h, p * p);
                let mh = h2 / (h2 + p2 + 1e-12);
                let mp = 1.0 - mh;
                // Centre-ness: 1 = identical L/R, 0.5 = unrelated, 0 = opposite.
                let (l, r) = (cur.l[k], cur.r[k]);
                let centre = (l + r).norm_sqr() / (2.0 * (l.norm_sqr() + r.norm_sqr()) + 1e-12);
                let cv = ramp(centre, 0.75, 0.97);
                let bass = mh * w_bass[k];
                let vocal = mh * (1.0 - w_bass[k]) * w_voice[k] * cv * cv;
                masks[k] = [vocal, mp, bass];
            }
            // Resynthesise the three stored stems for both channels.
            let s0 = start(c);
            for (stem, acc) in out.iter_mut().enumerate() {
                for ch in 0..2 {
                    let spec = if ch == 0 { &cur.l } else { &cur.r };
                    for k in 0..BINS {
                        buf[k] = spec[k] * masks[k][stem];
                    }
                    // A real signal has purely real DC and Nyquist bins.
                    buf[0].im = 0.0;
                    buf[BINS - 1].im = 0.0;
                    let _ = inv.process_with_scratch(&mut buf, &mut time, &mut scratch);
                    for i in 0..N {
                        let idx = s0 + i as isize;
                        if idx >= 0 && (idx as usize) < frames {
                            acc[idx as usize * 2 + ch] += time[i] * win[i] / N as f32;
                        }
                    }
                }
            }
            if c.is_multiple_of(256) {
                progress(c as f32 / total_frames as f32);
            }
        }
        progress(1.0);
        let to_i16 = |v: &Vec<f32>| -> Vec<i16> {
            v.iter()
                .map(|x| (x.clamp(-1.0, 1.0) * 32_767.0).round() as i16)
                .collect()
        };
        Ok(StemSet {
            vocals: to_i16(&out[0]),
            drums: to_i16(&out[1]),
            bass: to_i16(&out[2]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn energy_at(sig: &[i16], ch: usize, hz: f32, sr: f32) -> f32 {
        // Goertzel-like correlation over the middle of the signal.
        let n = sig.len() / 2;
        let (a, b) = (n / 4, 3 * n / 4);
        let (mut re, mut im) = (0.0f32, 0.0f32);
        for i in a..b {
            let x = sig[i * 2 + ch] as f32 / 32_768.0;
            let ph = TAU * hz * i as f32 / sr;
            re += x * ph.cos();
            im += x * ph.sin();
        }
        (re * re + im * im).sqrt() / (b - a) as f32
    }

    #[test]
    fn separates_bass_vocals_drums() {
        let sr = 44_100.0;
        let n = (sr * 4.0) as usize;
        let mut x = vec![0.0f32; n * 2];
        let mut seed = 1u32;
        for i in 0..n {
            let t = i as f32 / sr;
            let bass = 0.3 * (TAU * 55.0 * t).sin(); // centred bass
            let vocal = 0.2 * (TAU * 660.0 * t).sin(); // centred "voice"
            let synth = 0.2 * (TAU * 1_760.0 * t).sin(); // hard left melody
                                                         // Clicks every 0.25 s (broadband transient).
            let mut click = 0.0;
            if i % (sr as usize / 4) < 40 {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                click = (seed as f32 / u32::MAX as f32 - 0.5) * 0.8;
            }
            x[i * 2] = bass + vocal + synth + click;
            x[i * 2 + 1] = bass + vocal + click;
        }
        let stems = DspSeparator
            .separate(&x, sr as u32, &|_| {}, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(stems.vocals.len(), x.len());
        // Bass sine lands in the bass stem, not in vocals.
        assert!(energy_at(&stems.bass, 1, 55.0, sr) > 0.1);
        assert!(energy_at(&stems.vocals, 1, 55.0, sr) < 0.02);
        // Centred 660 Hz tone lands in vocals.
        assert!(
            energy_at(&stems.vocals, 1, 660.0, sr) > 0.06,
            "{}",
            energy_at(&stems.vocals, 1, 660.0, sr)
        );
        // The hard-left synth is not "vocal" (not centred).
        assert!(energy_at(&stems.vocals, 0, 1_760.0, sr) < 0.03);
        // Drums carry the clicks: much more energy around the click times.
        let d = &stems.drums;
        let at_click: f32 = (0..40).map(|i| (d[(11_025 + i) * 2] as f32).abs()).sum();
        let between: f32 = (0..40).map(|i| (d[(16_000 + i) * 2] as f32).abs()).sum();
        assert!(at_click > 4.0 * between, "{at_click} vs {between}");
    }

    #[test]
    fn cancel_stops() {
        let x = vec![0.0f32; 44_100 * 2];
        let r = DspSeparator.separate(&x, 44_100, &|_| {}, &AtomicBool::new(true));
        assert!(r.is_err());
    }
}
