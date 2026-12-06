//! Real-time beat tracker for a live input (BPM and beat phase).
//!
//! Runs on its own thread (never in the audio callback): the callback hands
//! its samples over through a ring buffer, [`LiveBeat::push`] turns them into
//! an onset envelope (1 ms resolution), and [`LiveBeat::analyze`] looks at the
//! last ≈6 s of it:
//!
//! 1. *Coarse search*: for each candidate tempo (70–180 BPM, 0.25 BPM steps)
//!    and each phase, the mean onset strength on the beat grid is computed.
//! 2. *Refinement*: the onset peaks next to the best grid are found and a
//!    straight line through "beat number → time" gives the tempo to a few
//!    hundredths of a BPM and the exact phase.
//!
//! Tempo changes are followed because old audio leaves the window.

use std::collections::VecDeque;

/// Envelope frames per second.
const RATE: f32 = 1000.0;
/// Length of the analysis window in frames (6 s).
const WINDOW: usize = 6000;
/// Shortest history that is analysed (frames).
const MIN_FRAMES: usize = 2500;
/// Tempo range searched.
const BPM_MIN: f32 = 70.0;
const BPM_MAX: f32 = 180.0;

/// Result of an analysis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveTempo {
    /// Tempo in beats per minute.
    pub bpm: f32,
    /// Position inside the current beat at the newest sample, 0..1
    /// (0 = on the beat).
    pub phase: f32,
    /// How clearly the beats stand out, 0..1.
    pub confidence: f32,
}

/// Onset envelope builder and tempo estimator for one live input.
pub struct LiveBeat {
    hop: usize,
    acc: f64,
    n: usize,
    prev: f32,
    env: VecDeque<f32>,
    total: u64,
}

impl LiveBeat {
    /// Create a tracker for audio at `sample_rate`.
    pub fn new(sample_rate: u32) -> Self {
        Self {
            hop: (sample_rate as f32 / RATE).round().max(1.0) as usize,
            acc: 0.0,
            n: 0,
            prev: 0.0,
            env: VecDeque::with_capacity(WINDOW + 8),
            total: 0,
        }
    }

    /// Feed mono samples.
    pub fn push(&mut self, samples: &[f32]) {
        for &x in samples {
            self.acc += (x * x) as f64;
            self.n += 1;
            if self.n >= self.hop {
                let level = (self.acc / self.n as f64).sqrt() as f32;
                // Onset = rise of the level (a click or a drum hit).
                let onset = (level - self.prev).max(0.0);
                self.prev = level;
                self.acc = 0.0;
                self.n = 0;
                if self.env.len() >= WINDOW {
                    self.env.pop_front();
                }
                self.env.push_back(onset);
                self.total += 1;
            }
        }
    }

    /// Forget everything (input changed).
    pub fn reset(&mut self) {
        self.env.clear();
        self.acc = 0.0;
        self.n = 0;
        self.prev = 0.0;
    }

    /// Seconds of audio in the window.
    pub fn seconds(&self) -> f32 {
        self.env.len() as f32 / RATE
    }

    /// Estimate tempo and phase from the window, `None` while there is too
    /// little (or no rhythmic) material.
    pub fn analyze(&self) -> Option<LiveTempo> {
        let n = self.env.len();
        if n < MIN_FRAMES {
            return None;
        }
        // Light smoothing (3 frames) and a contiguous copy.
        let raw: Vec<f32> = self.env.iter().copied().collect();
        let mut env = vec![0.0f32; n];
        for i in 0..n {
            let a = raw[i.saturating_sub(1)];
            let c = raw[(i + 1).min(n - 1)];
            env[i] = 0.25 * a + 0.5 * raw[i] + 0.25 * c;
        }
        let peak = env.iter().copied().fold(0.0f32, f32::max);
        if peak < 1e-4 {
            return None;
        }
        let mean_env = env.iter().sum::<f32>() / n as f32;
        // Coarse search.
        let mut best = (0.0f32, 0.0f32, 0.0f32); // score, period, phase
        let mut bpm = BPM_MIN;
        while bpm <= BPM_MAX {
            let period = 60.0 * RATE / bpm;
            let prior = {
                let z = (bpm / 125.0).ln() / 0.4;
                (-0.5 * z * z).exp()
            };
            let mut p = 0.0f32;
            while p < period {
                let mut sum = 0.0f32;
                let mut cnt = 0u32;
                let mut t = p;
                while t < (n - 1) as f32 {
                    let i = t as usize;
                    let f = t - i as f32;
                    sum += env[i] * (1.0 - f) + env[i + 1] * f;
                    cnt += 1;
                    t += period;
                }
                if cnt >= 3 {
                    let score = sum / cnt as f32 * (0.85 + 0.15 * prior);
                    if score > best.0 {
                        best = (score, period, p);
                    }
                }
                p += 1.0;
            }
            bpm += 0.25;
        }
        if best.0 <= mean_env * 1.5 {
            return None; // no clear pulse
        }
        let (score, period, phase0) = best;
        // Refinement: find the onset peak next to every expected beat.
        let mut pts: Vec<(f32, f32)> = Vec::new();
        let win = (period * 0.15).max(3.0) as isize;
        let mut k = 0u32;
        loop {
            let centre = phase0 + k as f32 * period;
            if centre > (n - 2) as f32 {
                break;
            }
            let c = centre.round() as isize;
            let (mut bi, mut bv) = (-1isize, 0.0f32);
            for i in (c - win).max(1)..=(c + win).min(n as isize - 2) {
                let v = env[i as usize];
                if v > bv {
                    bv = v;
                    bi = i;
                }
            }
            if bi > 0 && bv > score * 0.3 {
                let i = bi as usize;
                // Parabolic peak position.
                let (a, b, cc) = (env[i - 1], env[i], env[i + 1]);
                let den = a - 2.0 * b + cc;
                let off = if den.abs() > 1e-9 {
                    (0.5 * (a - cc) / den).clamp(-0.5, 0.5)
                } else {
                    0.0
                };
                pts.push((k as f32, i as f32 + off));
            }
            k += 1;
        }
        let (period, t0) = if pts.len() >= 4 {
            let m = pts.len() as f32;
            let (sk, st) = pts
                .iter()
                .fold((0.0, 0.0), |(a, b), (k, t)| (a + k, b + t));
            let (mk, mt) = (sk / m, st / m);
            let (mut num, mut den) = (0.0, 0.0);
            for (k, t) in &pts {
                num += (k - mk) * (t - mt);
                den += (k - mk) * (k - mk);
            }
            if den > 0.0 {
                let slope = num / den;
                (slope, mt - slope * mk)
            } else {
                (period, phase0)
            }
        } else {
            (period, phase0)
        };
        let bpm = 60.0 * RATE / period;
        if !(BPM_MIN - 1.0..=BPM_MAX + 1.0).contains(&bpm) {
            return None;
        }
        let now = (n - 1) as f32;
        let phase = ((now - t0) / period).rem_euclid(1.0);
        Some(LiveTempo {
            bpm,
            phase,
            confidence: (score / peak).clamp(0.0, 1.0),
        })
    }

    /// Frames processed so far (for tests and displays).
    pub fn frames(&self) -> u64 {
        self.total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    /// Click train (short decaying bursts) at `bpm`, starting at `t0`.
    fn clicks(bpm: f32, secs: f32, t0: f32) -> Vec<f32> {
        let n = (secs * SR as f32) as usize;
        let period = 60.0 / bpm * SR as f32;
        let mut out = vec![0.0f32; n];
        let mut t = t0 * SR as f32;
        let mut rng = 12345u32;
        while (t as usize) < n {
            let i = t as usize;
            for j in 0..300.min(n - i) {
                rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (rng >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                out[i + j] += noise * (-(j as f32) / 80.0).exp() * 0.8;
            }
            t += period;
        }
        out
    }

    fn run(bt: &mut LiveBeat, x: &[f32]) {
        for c in x.chunks(512) {
            bt.push(c);
        }
    }

    #[test]
    fn recognises_124_bpm_within_four_seconds() {
        let mut bt = LiveBeat::new(SR);
        run(&mut bt, &clicks(124.0, 4.0, 0.1));
        let t = bt.analyze().expect("tempo after 4 s");
        assert!((t.bpm - 124.0).abs() < 0.1, "{}", t.bpm);
    }

    #[test]
    fn works_for_other_tempi() {
        for bpm in [90.0f32, 110.0, 128.0, 140.0, 170.0] {
            let mut bt = LiveBeat::new(SR);
            run(&mut bt, &clicks(bpm, 5.0, 0.2));
            let t = bt.analyze().unwrap();
            assert!((t.bpm - bpm).abs() < 0.15, "{bpm}: {}", t.bpm);
        }
    }

    #[test]
    fn follows_a_tempo_change() {
        let mut bt = LiveBeat::new(SR);
        run(&mut bt, &clicks(124.0, 8.0, 0.1));
        assert!((bt.analyze().unwrap().bpm - 124.0).abs() < 0.1);
        run(&mut bt, &clicks(130.0, 8.0, 0.1));
        let t = bt.analyze().unwrap();
        assert!((t.bpm - 130.0).abs() < 0.2, "{}", t.bpm);
    }

    #[test]
    fn phase_points_at_the_beat() {
        let mut bt = LiveBeat::new(SR);
        // Last click is 0.1 s before the end; at 120 BPM a beat is 0.5 s.
        let x = clicks(120.0, 5.0, 0.0);
        run(&mut bt, &x[..(4.6 * SR as f32) as usize]);
        let t = bt.analyze().unwrap();
        // Clicks at 0, 0.5, … 4.5 → the newest click was 0.1 s ago.
        assert!((t.phase - 0.2).abs() < 0.05, "{}", t.phase);
    }

    #[test]
    fn silence_and_noise_give_no_tempo() {
        let mut bt = LiveBeat::new(SR);
        run(&mut bt, &vec![0.0; SR as usize * 5]);
        assert!(bt.analyze().is_none());
        let mut rng = 7u32;
        let noise: Vec<f32> = (0..SR as usize * 6)
            .map(|_| {
                rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((rng >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * 0.3
            })
            .collect();
        let mut bt = LiveBeat::new(SR);
        run(&mut bt, &noise);
        if let Some(t) = bt.analyze() {
            assert!(t.confidence < 0.6, "noise looks rhythmic: {t:?}");
        }
    }

    #[test]
    fn too_little_audio_gives_nothing() {
        let mut bt = LiveBeat::new(SR);
        run(&mut bt, &clicks(124.0, 1.0, 0.0));
        assert!(bt.analyze().is_none());
    }
}
