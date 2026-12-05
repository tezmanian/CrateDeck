//! Effect units: filter, beat-synced echo, reverb, flanger, phaser, bitcrusher.
//!
//! Every effect owns all of its memory from construction on (delay lines are
//! sized for the maximum delay), so switching effects or changing the tempo
//! never allocates on the audio thread.

use crate::dsp::{Smoother, Svf, SvfMode};
use std::f32::consts::TAU;

/// Available effect types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxKind {
    /// High-/low-pass filter (parameter < 0.5 low-pass, > 0.5 high-pass).
    Filter = 0,
    /// Beat-synchronised echo (parameter = feedback).
    Echo = 1,
    /// Reverb (parameter = room size).
    Reverb = 2,
    /// Flanger (parameter = feedback).
    Flanger = 3,
    /// Phaser (parameter = feedback).
    Phaser = 4,
    /// Bitcrusher (parameter = amount).
    Bitcrusher = 5,
}

impl FxKind {
    /// All effect types in display order.
    pub const ALL: [FxKind; 6] = [
        FxKind::Filter,
        FxKind::Echo,
        FxKind::Reverb,
        FxKind::Flanger,
        FxKind::Phaser,
        FxKind::Bitcrusher,
    ];

    /// Decode from the stored integer.
    pub fn from_u32(v: u32) -> Self {
        Self::ALL.get(v as usize).copied().unwrap_or(FxKind::Filter)
    }

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            FxKind::Filter => "Filter",
            FxKind::Echo => "Echo",
            FxKind::Reverb => "Reverb",
            FxKind::Flanger => "Flanger",
            FxKind::Phaser => "Phaser",
            FxKind::Bitcrusher => "Bitcrusher",
        }
    }

    /// Name of the parameter knob.
    pub fn param_name(self) -> &'static str {
        match self {
            FxKind::Filter => "Freq",
            FxKind::Echo | FxKind::Flanger | FxKind::Phaser => "Feedb.",
            FxKind::Reverb => "Size",
            FxKind::Bitcrusher => "Crush",
        }
    }

    /// Whether the effect leaves a tail that should ring out when switched off.
    fn has_tail(self) -> bool {
        matches!(self, FxKind::Echo | FxKind::Reverb)
    }
}

// ---------------------------------------------------------------------------

pub(crate) struct Delay {
    buf: Vec<[f32; 2]>,
    write: usize,
}

impl Delay {
    pub(crate) fn new(len: usize) -> Self {
        Self {
            buf: vec![[0.0; 2]; len.max(4)],
            write: 0,
        }
    }
    #[inline]
    pub(crate) fn push(&mut self, v: [f32; 2]) {
        self.buf[self.write] = v;
        self.write += 1;
        if self.write == self.buf.len() {
            self.write = 0;
        }
    }
    /// Read `delay` frames behind the last written frame (fractional).
    #[inline]
    pub(crate) fn read(&self, delay: f32) -> [f32; 2] {
        let len = self.buf.len();
        let d = delay.clamp(1.0, (len - 2) as f32);
        let pos = self.write as f32 - d;
        let pos = if pos < 0.0 { pos + len as f32 } else { pos };
        let i = pos as usize % len;
        let j = (i + 1) % len;
        let t = pos - pos.floor();
        let a = self.buf[i];
        let b = self.buf[j];
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    }
    pub(crate) fn clear(&mut self) {
        self.buf.fill([0.0; 2]);
    }
}

struct Comb {
    buf: Vec<f32>,
    idx: usize,
    store: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
            store: 0.0,
        }
    }
    #[inline]
    fn process(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.idx];
        self.store = out * (1.0 - damp) + self.store * damp;
        self.buf[self.idx] = x + self.store * feedback;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
    fn clear(&mut self) {
        self.buf.iter_mut().for_each(|v| *v = 0.0);
        self.store = 0.0;
    }
}

struct AllpassDelay {
    buf: Vec<f32>,
    idx: usize,
}

impl AllpassDelay {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
        }
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let b = self.buf[self.idx];
        let out = -x + b;
        self.buf[self.idx] = x + b * 0.5;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
    fn clear(&mut self) {
        self.buf.iter_mut().for_each(|v| *v = 0.0);
    }
}

/// Freeverb-style reverb (8 parallel combs + 4 series all-passes per side).
pub(crate) struct Reverb {
    combs: [Vec<Comb>; 2],
    aps: [Vec<AllpassDelay>; 2],
}

impl Reverb {
    pub(crate) fn new(sr: f32) -> Self {
        const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
        const APS: [usize; 4] = [556, 441, 341, 225];
        let scale = sr / 44_100.0;
        let mk = |spread: usize| {
            (
                COMBS
                    .iter()
                    .map(|&l| Comb::new(((l + spread) as f32 * scale) as usize))
                    .collect::<Vec<_>>(),
                APS.iter()
                    .map(|&l| AllpassDelay::new(((l + spread) as f32 * scale) as usize))
                    .collect::<Vec<_>>(),
            )
        };
        let (cl, al) = mk(0);
        let (cr, ar) = mk(23);
        Self {
            combs: [cl, cr],
            aps: [al, ar],
        }
    }
    #[inline]
    pub(crate) fn process(&mut self, input: [f32; 2], room: f32) -> [f32; 2] {
        let feedback = 0.7 + 0.28 * room;
        let damp = 0.35;
        let x = (input[0] + input[1]) * 0.015;
        let mut out = [0.0; 2];
        for (ch, o) in out.iter_mut().enumerate() {
            let mut acc = 0.0;
            for c in &mut self.combs[ch] {
                acc += c.process(x, feedback, damp);
            }
            for a in &mut self.aps[ch] {
                acc = a.process(acc);
            }
            *o = acc;
        }
        out
    }
    pub(crate) fn clear(&mut self) {
        for side in &mut self.combs {
            side.iter_mut().for_each(Comb::clear);
        }
        for side in &mut self.aps {
            side.iter_mut().for_each(AllpassDelay::clear);
        }
    }
}

/// First-order all-pass used by the phaser.
#[derive(Clone, Copy, Default)]
struct Ap1 {
    z: [f32; 2],
}

impl Ap1 {
    #[inline]
    fn process(&mut self, ch: usize, x: f32, a: f32) -> f32 {
        let y = -a * x + self.z[ch];
        self.z[ch] = x + a * y;
        y
    }
}

/// The state of one effect unit for one deck.
pub struct FxState {
    sr: f32,
    kind: FxKind,
    wet: Smoother,
    input: Smoother,
    delay_time: Smoother,
    echo: Delay,
    flanger: Delay,
    reverb: Reverb,
    svf: Svf,
    phaser: [Ap1; 6],
    phaser_fb: [f32; 2],
    lfo: f32,
    crush_hold: [f32; 2],
    crush_count: f32,
    counter: u32,
    filter_mode: SvfMode,
}

impl FxState {
    /// Allocate an effect state (≈ 4 s of echo memory).
    pub fn new(sr: f32) -> Self {
        Self {
            sr,
            kind: FxKind::Filter,
            wet: Smoother::new(0.0, 20.0, sr),
            input: Smoother::new(0.0, 10.0, sr),
            delay_time: Smoother::new(sr * 0.5, 60.0, sr),
            echo: Delay::new((sr * 4.2) as usize),
            flanger: Delay::new((sr * 0.03) as usize),
            reverb: Reverb::new(sr),
            svf: Svf::default(),
            phaser: [Ap1::default(); 6],
            phaser_fb: [0.0; 2],
            lfo: 0.0,
            crush_hold: [0.0; 2],
            crush_count: 0.0,
            counter: 0,
            filter_mode: SvfMode::Low,
        }
    }

    fn reset(&mut self) {
        self.echo.clear();
        self.flanger.clear();
        self.reverb.clear();
        self.svf.reset();
        self.phaser = [Ap1::default(); 6];
        self.phaser_fb = [0.0; 2];
        self.crush_hold = [0.0; 2];
    }

    /// Is the effect silent and bypassable?
    pub fn idle(&self, enabled: bool) -> bool {
        !enabled && self.wet.value() < 1e-4 && (!self.kind.has_tail() || self.input.value() < 1e-4)
    }

    /// Process one stereo frame in place.
    ///
    /// * `beat_sec` – length of one beat of the routed deck (for sync).
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        frame: &mut [f32; 2],
        kind: FxKind,
        enabled: bool,
        wet: f32,
        param: f32,
        beats: f32,
        beat_sec: f32,
    ) {
        if kind != self.kind {
            self.kind = kind;
            self.reset();
        }
        let tail = kind.has_tail();
        let wet_target = if enabled || tail { wet } else { 0.0 };
        let w = self.wet.next(wet_target);
        let inp = self.input.next(if enabled { 1.0 } else { 0.0 });
        if self.idle(enabled) {
            return;
        }
        let dry = *frame;
        let sr = self.sr;
        let period = (beats.max(1.0 / 32.0) * beat_sec).max(0.001);
        match kind {
            FxKind::Filter => {
                if self.counter == 0 {
                    let p = param.clamp(0.0, 1.0);
                    let (fc, mode) = if p < 0.5 {
                        (
                            20_000.0 * (80.0f32 / 20_000.0).powf((0.5 - p) * 2.0),
                            SvfMode::Low,
                        )
                    } else {
                        (
                            20.0 * (10_000.0f32 / 20.0).powf((p - 0.5) * 2.0),
                            SvfMode::High,
                        )
                    };
                    self.filter_mode = mode;
                    self.svf.set(fc, 1.4, sr);
                }
                let mut y = [0.0; 2];
                for (ch, v) in y.iter_mut().enumerate() {
                    *v = self.svf.process(ch, dry[ch], self.filter_mode);
                }
                let m = w * inp;
                frame[0] = dry[0] + (y[0] - dry[0]) * m;
                frame[1] = dry[1] + (y[1] - dry[1]) * m;
            }
            FxKind::Echo => {
                let d = self.delay_time.next((period * sr).min(sr * 4.0));
                let fb = 0.2 + 0.7 * param.clamp(0.0, 1.0);
                let echoed = self.echo.read(d);
                self.echo.push([
                    dry[0] * inp + echoed[1] * fb, // ping-pong
                    dry[1] * inp + echoed[0] * fb,
                ]);
                frame[0] = dry[0] + echoed[0] * w;
                frame[1] = dry[1] + echoed[1] * w;
            }
            FxKind::Reverb => {
                let r = self.reverb.process([dry[0] * inp, dry[1] * inp], param);
                frame[0] = dry[0] + r[0] * w;
                frame[1] = dry[1] + r[1] * w;
            }
            FxKind::Flanger => {
                self.lfo = (self.lfo + 1.0 / (period * 4.0 * sr)) % 1.0;
                let m = 0.5 - 0.5 * (TAU * self.lfo).cos();
                let d = sr * (0.0008 + 0.006 * m);
                let fb = 0.85 * param.clamp(0.0, 1.0);
                let del = self.flanger.read(d);
                self.flanger
                    .push([dry[0] + del[0] * fb, dry[1] + del[1] * fb]);
                let mix = w * inp;
                frame[0] = dry[0] * (1.0 - 0.5 * mix) + del[0] * 0.5 * mix;
                frame[1] = dry[1] * (1.0 - 0.5 * mix) + del[1] * 0.5 * mix;
            }
            FxKind::Phaser => {
                self.lfo = (self.lfo + 1.0 / (period * 4.0 * sr)) % 1.0;
                let m = 0.5 - 0.5 * (TAU * self.lfo).cos();
                let fc = 200.0 * (20.0f32).powf(m);
                let t = (std::f32::consts::PI * fc / sr).tan();
                let a = (1.0 - t) / (1.0 + t);
                let fb = 0.8 * param.clamp(0.0, 1.0);
                let mut y = [0.0; 2];
                for (ch, out) in y.iter_mut().enumerate() {
                    let mut s = dry[ch] + self.phaser_fb[ch] * fb;
                    for st in &mut self.phaser {
                        s = st.process(ch, s, a);
                    }
                    self.phaser_fb[ch] = s;
                    *out = s;
                }
                let mix = w * inp;
                frame[0] = dry[0] * (1.0 - 0.5 * mix) + y[0] * 0.5 * mix;
                frame[1] = dry[1] * (1.0 - 0.5 * mix) + y[1] * 0.5 * mix;
            }
            FxKind::Bitcrusher => {
                let amt = param.clamp(0.0, 1.0);
                let bits = 16.0 - 13.0 * amt;
                let steps = 2f32.powf(bits - 1.0);
                let hold = 1.0 + 30.0 * amt * amt;
                self.crush_count += 1.0;
                if self.crush_count >= hold {
                    self.crush_count -= hold;
                    for (h, v) in self.crush_hold.iter_mut().zip(dry.iter()) {
                        *h = (*v * steps).round() / steps;
                    }
                }
                let mix = w * inp;
                frame[0] = dry[0] + (self.crush_hold[0] - dry[0]) * mix;
                frame[1] = dry[1] + (self.crush_hold[1] - dry[1]) * mix;
            }
        }
        self.counter = (self.counter + 1) % 16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_repeats_after_one_beat() {
        let sr = 48_000.0;
        let mut fx = FxState::new(sr);
        let beat = 0.5; // 120 BPM
        let mut out = vec![];
        let click = 4800; // after the 10–20 ms fade-in of the unit
        for i in 0..(sr as usize) {
            let mut fr = if i == click { [1.0, 1.0] } else { [0.0, 0.0] };
            fx.process(&mut fr, FxKind::Echo, true, 1.0, 0.0, 1.0, beat);
            out.push(fr[0].abs() + fr[1].abs());
        }
        let peak_idx = out[click + 100..]
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .map(|(i, _)| i + click + 100)
            .unwrap();
        let t = (peak_idx - click) as f32 / sr;
        assert!(out[peak_idx] > 0.1, "echo level {}", out[peak_idx]);
        assert!((t - 0.5).abs() < 0.01, "first echo at {t}s");
    }

    #[test]
    fn disabled_effects_are_transparent() {
        let sr = 44_100.0;
        for kind in FxKind::ALL {
            let mut fx = FxState::new(sr);
            for i in 0..2000 {
                let x = (i as f32 * 0.05).sin();
                let mut fr = [x, x];
                fx.process(&mut fr, kind, false, 1.0, 0.5, 1.0, 0.5);
                assert!((fr[0] - x).abs() < 1e-6, "{kind:?}");
            }
        }
    }

    #[test]
    fn effects_stay_finite() {
        let sr = 44_100.0;
        for kind in FxKind::ALL {
            let mut fx = FxState::new(sr);
            for i in 0..44_100 {
                let x = ((i as f32) * 0.031).sin() * 0.8;
                let mut fr = [x, -x];
                fx.process(&mut fr, kind, true, 1.0, 1.0, 0.25, 0.47);
                assert!(fr[0].is_finite() && fr[0].abs() < 8.0, "{kind:?}");
            }
        }
    }
}
