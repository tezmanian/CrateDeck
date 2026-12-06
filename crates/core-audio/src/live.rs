//! Live inputs: sample bus from the input callback to the engine, the
//! microphone channel strip and the talkover (ducking) logic.
//!
//! * [`LiveBus`] is a fixed ring of atomics: the input callback writes frames
//!   without allocating or locking, any number of readers (the engine, the
//!   beat tracker thread) follow with their own position.
//! * [`LiveReader`] pulls frames at the engine's rate (linear resampling if
//!   the input device runs at another rate) and holds a small, constant
//!   latency; it re-synchronises after dropouts.
//! * [`MicStrip`] is gain plus a two-band EQ, [`Talkover`] turns the
//!   microphone level into a gain reduction for the music.
//!
//! Everything on the audio side is allocation-free.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::atomic::{AtomicF32, AtomicU32Cell, Flag};

/// Frames kept in a bus (≈ 680 ms at 48 kHz).
pub const BUS_FRAMES: usize = 1 << 15;
const MASK: u64 = BUS_FRAMES as u64 - 1;

/// Single-writer ring of stereo frames.
pub struct LiveBus {
    data: Box<[AtomicU32]>,
    written: AtomicU64,
}

impl std::fmt::Debug for LiveBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LiveBus({} frames)", self.written())
    }
}

impl Default for LiveBus {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveBus {
    /// Create an empty bus (allocates once).
    pub fn new() -> Self {
        Self {
            data: (0..BUS_FRAMES * 2).map(|_| AtomicU32::new(0)).collect(),
            written: AtomicU64::new(0),
        }
    }

    /// Append one frame (writer thread only).
    #[inline]
    pub fn push(&self, l: f32, r: f32) {
        let w = self.written.load(Ordering::Relaxed);
        let i = (w & MASK) as usize * 2;
        self.data[i].store(l.to_bits(), Ordering::Relaxed);
        self.data[i + 1].store(r.to_bits(), Ordering::Relaxed);
        self.written.store(w + 1, Ordering::Release);
    }

    /// Frames written so far.
    #[inline]
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Acquire)
    }

    /// Frame number `n` (must be within the last [`BUS_FRAMES`] − 1 frames).
    #[inline]
    pub fn frame(&self, n: u64) -> [f32; 2] {
        let i = (n & MASK) as usize * 2;
        [
            f32::from_bits(self.data[i].load(Ordering::Relaxed)),
            f32::from_bits(self.data[i + 1].load(Ordering::Relaxed)),
        ]
    }

    /// Copy the mono mix of frames `from..to` (for non-real-time readers).
    /// Returns the first frame that was really available.
    pub fn read_mono(&self, from: u64, to: u64, out: &mut Vec<f32>) -> u64 {
        let w = self.written();
        let to = to.min(w);
        let from = from.max(w.saturating_sub(BUS_FRAMES as u64 - 2));
        for n in from..to {
            let f = self.frame(n);
            out.push(0.5 * (f[0] + f[1]));
        }
        from
    }
}

/// Follows a [`LiveBus`] at the engine's rate.
#[derive(Debug, Clone, Default)]
pub struct LiveReader {
    /// Position in input frames (fractional).
    pub pos: f64,
    primed: bool,
    /// Dropouts since start (underruns and re-syncs).
    pub dropouts: u32,
}

impl LiveReader {
    /// Forget the position (stream restarted or deck switched).
    pub fn reset(&mut self) {
        self.primed = false;
    }

    /// Fill `out` from the bus. `ratio` = input rate / output rate;
    /// `target` = wanted distance behind the writer in input frames (the
    /// latency). Returns the current distance in input frames.
    pub fn pull(&mut self, bus: &LiveBus, ratio: f64, target: f64, out: &mut [[f32; 2]]) -> f64 {
        let w = bus.written() as f64;
        let need = out.len() as f64 * ratio + 2.0;
        let fill = w - self.pos;
        if !self.primed || fill < 0.0 || fill > BUS_FRAMES as f64 * 0.5 {
            if self.primed {
                self.dropouts += 1;
            }
            self.pos = (w - target - need).max(0.0);
            self.primed = true;
        } else if fill < need {
            // Underrun: the writer is not ahead far enough (e.g. the input
            // block is larger than the output block). Wait with silence and
            // move back so the next block finds enough.
            self.dropouts += 1;
            out.iter_mut().for_each(|f| *f = [0.0; 2]);
            self.pos = (w - target - need).max(0.0);
            return target;
        }
        // Gentle drift correction towards the target distance.
        let err = ((w - self.pos) - need - target) / target.max(1.0);
        let step = ratio * (1.0 + 0.0005 * err.clamp(-1.0, 1.0));
        for f in out.iter_mut() {
            let i = self.pos.floor();
            let frac = (self.pos - i) as f32;
            let a = bus.frame(i as u64);
            let b = bus.frame(i as u64 + 1);
            *f = [a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac];
            self.pos += step;
        }
        w - self.pos
    }
}

/// Microphone channel settings (atomics, set from the GUI).
#[derive(Debug)]
pub struct MicParams {
    /// Microphone on the master.
    pub on: Flag,
    /// Input gain in dB.
    pub gain_db: AtomicF32,
    /// Bass EQ in dB.
    pub low_db: AtomicF32,
    /// Treble EQ in dB.
    pub high_db: AtomicF32,
    /// The microphone is also heard in the headphones.
    pub to_phones: Flag,
    /// Talkover on.
    pub talk_on: Flag,
    /// Level (dBFS) above which the music is lowered.
    pub talk_threshold_db: AtomicF32,
    /// How far the music is lowered, dB.
    pub talk_duck_db: AtomicF32,
    /// Attack time, ms.
    pub talk_attack_ms: AtomicF32,
    /// Release time, ms.
    pub talk_release_ms: AtomicF32,
    /// Peak level 0..1 (display).
    pub level: AtomicF32,
    /// Current reduction of the music in dB (display).
    pub ducking_db: AtomicF32,
    /// The input clipped.
    pub clip: Flag,
}

impl Default for MicParams {
    fn default() -> Self {
        Self {
            on: Flag::new(false),
            gain_db: AtomicF32::new(0.0),
            low_db: AtomicF32::new(0.0),
            high_db: AtomicF32::new(0.0),
            to_phones: Flag::new(true),
            talk_on: Flag::new(false),
            talk_threshold_db: AtomicF32::new(-30.0),
            talk_duck_db: AtomicF32::new(12.0),
            talk_attack_ms: AtomicF32::new(30.0),
            talk_release_ms: AtomicF32::new(600.0),
            level: AtomicF32::new(0.0),
            ducking_db: AtomicF32::new(0.0),
            clip: Flag::new(false),
        }
    }
}

/// Settings of the live inputs shared by all sources.
#[derive(Debug)]
pub struct LiveParams {
    /// Sample rate of the input stream (0 = no live input running).
    pub rate: AtomicU32Cell,
    /// "Monitor direkt": shortest possible buffering of live decks.
    pub direct: Flag,
    /// Estimated latency of live decks in ms (display).
    pub latency_ms: AtomicF32,
}

impl Default for LiveParams {
    fn default() -> Self {
        Self {
            rate: AtomicU32Cell::new(0),
            direct: Flag::new(false),
            latency_ms: AtomicF32::new(0.0),
        }
    }
}

/// Gain and two-band EQ of the microphone.
#[derive(Debug, Clone, Default)]
pub struct MicStrip {
    lp_lo: f32,
    lp_hi: f32,
}

impl MicStrip {
    /// Process one sample. `lo`/`hi`: linear gains of the bands (below
    /// ≈250 Hz and above ≈3 kHz); `sr` the sample rate.
    #[inline]
    pub fn process(&mut self, x: f32, gain: f32, lo: f32, hi: f32, sr: f32) -> f32 {
        let a_lo = 1.0 - (-std::f32::consts::TAU * 250.0 / sr).exp();
        let a_hi = 1.0 - (-std::f32::consts::TAU * 3000.0 / sr).exp();
        let x = x * gain;
        self.lp_lo += (x - self.lp_lo) * a_lo;
        self.lp_hi += (x - self.lp_hi) * a_hi;
        let low = self.lp_lo;
        let high = x - self.lp_hi;
        // Shelves: x + (gain − 1) · band.
        x + (lo - 1.0) * low + (hi - 1.0) * high
    }
}

/// dB → linear.
#[inline]
pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Talkover: lowers the music while the microphone is louder than the
/// threshold.
#[derive(Debug, Clone)]
pub struct Talkover {
    env: f32,
    gain: f32,
}

impl Default for Talkover {
    fn default() -> Self {
        Self {
            env: 0.0,
            gain: 1.0,
        }
    }
}

impl Talkover {
    /// Music gain for this sample, given the microphone sample `mic`.
    /// `enabled = false` releases back to 1.0.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn next(
        &mut self,
        mic: f32,
        enabled: bool,
        threshold_db: f32,
        duck_db: f32,
        attack_ms: f32,
        release_ms: f32,
        sr: f32,
    ) -> f32 {
        // Level detector: instant attack, 80 ms release (no chatter on the
        // gaps between words).
        let a = mic.abs();
        if a > self.env {
            self.env = a;
        } else {
            self.env += (a - self.env) * (1.0 - (-1.0 / (0.08 * sr)).exp());
        }
        let loud = enabled && self.env > db_to_gain(threshold_db);
        let target = if loud {
            db_to_gain(-duck_db.abs())
        } else {
            1.0
        };
        let ms = if target < self.gain {
            attack_ms
        } else {
            release_ms
        };
        let k = 1.0 - (-1.0 / (ms.max(0.1) * 0.001 * sr)).exp();
        self.gain += (target - self.gain) * k;
        self.gain
    }

    /// Current reduction in dB (≥ 0).
    pub fn reduction_db(&self) -> f32 {
        -20.0 * self.gain.max(1e-6).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    #[test]
    fn reader_follows_the_writer_with_constant_latency() {
        let bus = LiveBus::new();
        let mut rd = LiveReader::default();
        let mut n = 0u64;
        let mut out = vec![[0.0f32; 2]; 256];
        let mut last = None;
        let mut warm = 0;
        for blk in 0..200 {
            // The writer delivers in blocks of 192 frames, a ramp.
            for _ in 0..(if blk % 2 == 0 { 192 } else { 320 }) {
                bus.push(n as f32, -(n as f32));
                n += 1;
            }
            let d = rd.pull(&bus, 1.0, 512.0, &mut out);
            if blk == 20 {
                warm = rd.dropouts;
            }
            if blk > 20 {
                // Output is a continuous ramp.
                for w in out.windows(2) {
                    let step = w[1][0] - w[0][0];
                    assert!((step - 1.0).abs() < 0.05, "{step}");
                }
                if let Some(l) = last {
                    let _: f32 = l;
                }
                last = Some(out[0][0]);
                assert!(d > 0.0 && d < 2000.0, "{d}");
            }
        }
        assert_eq!(rd.dropouts, warm);
    }

    #[test]
    fn reader_resamples_other_rates() {
        let bus = LiveBus::new();
        let mut rd = LiveReader::default();
        let mut out = vec![[0.0f32; 2]; 256];
        let mut n = 0u64;
        // Input at 44.1 kHz, output 48 kHz: ratio 0.91875.
        let ratio = 44_100.0 / 48_000.0;
        for blk in 0..300 {
            for _ in 0..235 {
                let t = n as f32 / 44_100.0;
                let s = (t * 440.0 * std::f32::consts::TAU).sin();
                bus.push(s, s);
                n += 1;
            }
            rd.pull(&bus, ratio, 600.0, &mut out);
            if blk > 30 {
                let mut maxd = 0.0f32;
                for w in out.windows(2) {
                    maxd = maxd.max((w[1][0] - w[0][0]).abs());
                }
                // 440 Hz at 48 kHz: at most ≈ 0.06 per sample.
                assert!(maxd < 0.07, "{maxd}");
            }
        }
    }

    #[test]
    fn reader_recovers_from_a_stall() {
        let bus = LiveBus::new();
        let mut rd = LiveReader::default();
        let mut out = vec![[0.0f32; 2]; 128];
        for _ in 0..10 {
            for _ in 0..128 {
                bus.push(0.1, 0.1);
            }
            rd.pull(&bus, 1.0, 256.0, &mut out);
        }
        // The input stops: the reader gets silence, no panic, no garbage.
        rd.pull(&bus, 1.0, 256.0, &mut out);
        rd.pull(&bus, 1.0, 256.0, &mut out);
        // And starts again.
        for _ in 0..4 {
            for _ in 0..128 {
                bus.push(0.1, 0.1);
            }
            rd.pull(&bus, 1.0, 256.0, &mut out);
        }
        assert!(out.iter().all(|f| (f[0] - 0.1).abs() < 1e-3));
    }

    #[test]
    fn talkover_ducks_on_speech_and_releases() {
        let mut t = Talkover::default();
        let mut g = 1.0;
        // Silence: no ducking.
        for _ in 0..4800 {
            g = t.next(0.001, true, -30.0, 12.0, 30.0, 600.0, SR);
        }
        assert!((g - 1.0).abs() < 1e-3);
        // Speech (−10 dBFS): after 5 attack times at −12 dB.
        let mut reached_at = None;
        for i in 0..SR as usize {
            let s = 0.3 * (i as f32 * 0.07).sin();
            g = t.next(s, true, -30.0, 12.0, 30.0, 600.0, SR);
            if reached_at.is_none() && g < db_to_gain(-11.5) {
                reached_at = Some(i);
            }
        }
        assert!((g - db_to_gain(-12.0)).abs() < 0.01, "{g}");
        let ms = reached_at.expect("ducked") as f32 / SR * 1000.0;
        assert!(ms < 200.0, "attack took {ms} ms");
        // Speech stops: back to unity after a few release times.
        for _ in 0..(SR * 3.0) as usize {
            g = t.next(0.0, true, -30.0, 12.0, 30.0, 600.0, SR);
        }
        assert!((g - 1.0).abs() < 0.01, "{g}");
        assert!(t.reduction_db() < 0.1);
    }

    #[test]
    fn talkover_off_never_ducks_and_threshold_is_respected() {
        let mut t = Talkover::default();
        let mut g = 1.0;
        for i in 0..SR as usize {
            let s = 0.5 * (i as f32 * 0.1).sin();
            g = t.next(s, false, -30.0, 12.0, 30.0, 600.0, SR);
        }
        assert!((g - 1.0).abs() < 1e-3);
        // A signal below the threshold (−50 dBFS) doesn't trigger it.
        let mut t = Talkover::default();
        for i in 0..SR as usize {
            let s = 0.003 * (i as f32 * 0.1).sin();
            g = t.next(s, true, -30.0, 12.0, 30.0, 600.0, SR);
        }
        assert!((g - 1.0).abs() < 1e-3);
    }

    #[test]
    fn mic_strip_eq_shapes_the_bands() {
        let sr = 48_000.0;
        let rms = |freq: f32, lo: f32, hi: f32| {
            let mut m = MicStrip::default();
            let mut acc = 0.0;
            let n = 48_000;
            for i in 0..n {
                let x = (i as f32 * freq * std::f32::consts::TAU / sr).sin() * 0.5;
                let y = m.process(x, 1.0, lo, hi, sr);
                if i > 4000 {
                    acc += y * y;
                }
            }
            (acc / (n - 4000) as f32).sqrt() / (0.5 / 2f32.sqrt())
        };
        // Flat: unity at all frequencies.
        for f in [60.0, 1000.0, 8000.0] {
            assert!((rms(f, 1.0, 1.0) - 1.0).abs() < 0.1, "{f}");
        }
        // Bass cut lowers 60 Hz, leaves 1 kHz.
        assert!(rms(60.0, 0.1, 1.0) < 0.3);
        assert!((rms(1000.0, 0.1, 1.0) - 1.0).abs() < 0.3);
        // Treble cut lowers 8 kHz.
        assert!(rms(8000.0, 1.0, 0.1) < 0.45);
    }
}
