//! One-knob channel effects, like the "colour" effects of DJ mixers: the
//! knob of each channel is off in the centre and turns one effect on, with
//! a different variant to the left and to the right. Which effect is
//! chosen for all channels at once (mixer parameter).
//!
//! Echo and reverb leave a tail: when the knob goes back to the centre (or
//! another effect is chosen) no new sound is sent in, but what is in the
//! delay line / reverb rings out. Once everything is quiet the effect is
//! bypassed and the channel is bit-identical to the dry signal.
//!
//! All memory is allocated in [`ColorFx::new`]; nothing allocates while
//! processing.

use std::f32::consts::TAU;

use crate::dsp::{Smoother, Svf, SvfMode};
use crate::fx::{Delay, Reverb};

/// The channel effect chosen in the mixer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChannelFx {
    /// Sweep filter: left low-pass, right high-pass (the classic).
    #[default]
    Filter = 0,
    /// Beat-synced echo with filtered repeats: left ¼ beat, right ¾ beat.
    DubEcho = 1,
    /// Reverb: left dark (low-passed), right bright (high-passed).
    Space = 2,
    /// White noise through a sweeping filter: left low-pass, right high-pass.
    Noise = 3,
    /// Left: beat-synced gate (16ths), right: bitcrusher.
    GateCrush = 4,
    /// Pitch wobble: left slow and deep, right fast vibrato.
    Pitch = 5,
}

impl ChannelFx {
    /// All channel effects in display order.
    pub const ALL: [ChannelFx; 6] = [
        ChannelFx::Filter,
        ChannelFx::DubEcho,
        ChannelFx::Space,
        ChannelFx::Noise,
        ChannelFx::GateCrush,
        ChannelFx::Pitch,
    ];

    /// Decode from the stored integer.
    pub fn from_u32(v: u32) -> Self {
        Self::ALL.get(v as usize).copied().unwrap_or_default()
    }

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            ChannelFx::Filter => "Filter",
            ChannelFx::DubEcho => "Dub Echo",
            ChannelFx::Space => "Space",
            ChannelFx::Noise => "Noise",
            ChannelFx::GateCrush => "Gate/Crush",
            ChannelFx::Pitch => "Pitch",
        }
    }

    /// Stable id (MCP, config).
    pub fn id(self) -> &'static str {
        match self {
            ChannelFx::Filter => "filter",
            ChannelFx::DubEcho => "dub_echo",
            ChannelFx::Space => "space",
            ChannelFx::Noise => "noise",
            ChannelFx::GateCrush => "gate_crush",
            ChannelFx::Pitch => "pitch",
        }
    }

    /// Parse an id.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }

    /// Short knob labels: (left variant, centre, right variant).
    pub fn knob_labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            ChannelFx::Filter => ("LPF", "FILTER", "HPF"),
            ChannelFx::DubEcho => ("ECHO ¼", "ECHO", "ECHO ¾"),
            ChannelFx::Space => ("DARK", "SPACE", "BRIGHT"),
            ChannelFx::Noise => ("NOISE LP", "NOISE", "NOISE HP"),
            ChannelFx::GateCrush => ("GATE", "GATE/CR", "CRUSH"),
            ChannelFx::Pitch => ("WOBBLE", "PITCH", "VIBRATO"),
        }
    }
}

/// Knob travel (absolute) below which the effect is off.
const DEAD: f32 = 0.02;
/// A tail below this level (≈ −100 dBFS) counts as silent.
const SILENT: f32 = 1e-5;
/// Echo time of the left / right variant (beats).
const ECHO_BEATS: [f32; 2] = [0.25, 0.75];
/// Longest echo (seconds of delay memory).
const ECHO_MAX_SEC: f32 = 2.5;

/// Effect amount 0..1 of a knob position −1..1.
#[inline]
fn amount(k: f32) -> f32 {
    ((k.abs() - DEAD) / (1.0 - DEAD)).clamp(0.0, 1.0)
}

/// One-pole low-pass coefficient for a cutoff.
fn one_pole(fc: f32, sr: f32) -> f32 {
    1.0 - (-TAU * fc / sr).exp()
}

/// State of the channel effect of one channel.
pub struct ColorFx {
    sr: f32,
    kind: ChannelFx,
    knob: Smoother,
    // Dub echo.
    echo: Delay,
    echo_time: Smoother,
    echo_fb: f32,
    echo_side: usize,
    echo_lp: [f32; 2],
    echo_hp: [f32; 2],
    lp_c: f32,
    hp_c: f32,
    echo_alive: bool,
    // Space.
    reverb: Reverb,
    room: f32,
    rev_svf: Svf,
    rev_mode: SvfMode,
    rev_alive: bool,
    // Noise.
    seed: u32,
    noise_svf: Svf,
    noise_mode: SvfMode,
    // Gate / crush.
    gate: Smoother,
    crush_hold: [f32; 2],
    crush_count: f32,
    // Pitch.
    vib: Delay,
    lfo: f32,
    counter: u32,
}

impl ColorFx {
    /// Allocate for a sample rate.
    pub fn new(sr: f32) -> Self {
        Self {
            sr,
            kind: ChannelFx::Filter,
            knob: Smoother::new(0.0, 15.0, sr),
            echo: Delay::new((sr * ECHO_MAX_SEC) as usize + 8),
            echo_time: Smoother::new(sr * 0.375, 80.0, sr),
            echo_fb: 0.5,
            echo_side: 1,
            echo_lp: [0.0; 2],
            echo_hp: [0.0; 2],
            lp_c: one_pole(2_800.0, sr),
            hp_c: one_pole(250.0, sr),
            echo_alive: false,
            reverb: Reverb::new(sr),
            room: 0.6,
            rev_svf: Svf::default(),
            rev_mode: SvfMode::Low,
            rev_alive: false,
            seed: 0x1234_5678,
            noise_svf: Svf::default(),
            noise_mode: SvfMode::Low,
            gate: Smoother::new(1.0, 1.5, sr),
            crush_hold: [0.0; 2],
            crush_count: 0.0,
            vib: Delay::new((sr * 0.03) as usize + 8),
            lfo: 0.0,
            counter: 0,
        }
    }

    /// Nothing sounds: the channel passes unchanged (bit-identical).
    pub fn is_idle(&self) -> bool {
        self.knob.value() == 0.0 && !self.echo_alive && !self.rev_alive
    }

    #[inline]
    fn noise(&mut self) -> f32 {
        // xorshift32 → −1..1
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    /// Process a block in place.
    ///
    /// * `kind` – effect chosen in the mixer,
    /// * `target` – knob −1..1 (0 = off),
    /// * `beat_sec` – beat length at the deck's tempo,
    /// * `beat0` – beat index at the first frame, `beat_step` – beats per
    ///   frame (for the gate).
    pub fn process(
        &mut self,
        out: &mut [[f32; 2]],
        kind: ChannelFx,
        target: f32,
        beat_sec: f32,
        beat0: f64,
        beat_step: f64,
    ) {
        let target = if kind == ChannelFx::Filter {
            0.0
        } else {
            target.clamp(-1.0, 1.0)
        };
        if kind != self.kind {
            // The knob position carries over; tails keep ringing.
            self.kind = kind;
            self.gate.reset(1.0);
            self.vib.clear();
            self.noise_svf.reset();
        }
        if self.is_idle() && target == 0.0 {
            return;
        }
        let sr = self.sr;
        let mut tail = 0.0f32;
        let mut sent = false;
        for (i, f) in out.iter_mut().enumerate() {
            let mut k = self.knob.next(target);
            if target == 0.0 && k.abs() < 1e-5 {
                self.knob.reset(0.0);
                k = 0.0;
            }
            let a = amount(k);
            let right = k > 0.0;
            let dry = *f;
            let mut y = dry;
            // --- Dub echo (also its tail) ---------------------------------
            let send = if kind == ChannelFx::DubEcho { a } else { 0.0 };
            if send > 0.0 || self.echo_alive {
                if send > 0.0 {
                    self.echo_side = usize::from(right);
                    self.echo_fb = 0.4 + 0.35 * a;
                    sent = true;
                    self.echo_alive = true;
                }
                let beats = ECHO_BEATS[self.echo_side];
                let want = (beats * beat_sec * sr).clamp(64.0, sr * ECHO_MAX_SEC - 4.0);
                let d = self.echo_time.next(want);
                let e = self.echo.read(d);
                // Repeats get darker and thinner (band-limited feedback).
                let mut fb = [0.0f32; 2];
                for ch in 0..2 {
                    self.echo_lp[ch] += (e[ch] - self.echo_lp[ch]) * self.lp_c;
                    self.echo_hp[ch] += (self.echo_lp[ch] - self.echo_hp[ch]) * self.hp_c;
                    fb[ch] = (self.echo_lp[ch] - self.echo_hp[ch]) * self.echo_fb;
                }
                self.echo
                    .push([dry[0] * send + fb[0], dry[1] * send + fb[1]]);
                y[0] += e[0] * 0.8;
                y[1] += e[1] * 0.8;
                tail = tail.max(e[0].abs()).max(e[1].abs());
            }
            // --- Space (also its tail) ---------------------------------------
            let send = if kind == ChannelFx::Space { a } else { 0.0 };
            if send > 0.0 || self.rev_alive {
                if send > 0.0 {
                    self.room = 0.55 + 0.4 * a;
                    sent = true;
                    self.rev_alive = true;
                    if self.counter == 0 {
                        // Left: darker the further; right: brighter.
                        let (fc, mode) = if right {
                            (150.0 * 20f32.powf(a), SvfMode::High)
                        } else {
                            (9_000.0 * (0.06f32).powf(a), SvfMode::Low)
                        };
                        self.rev_mode = mode;
                        self.rev_svf.set(fc, 0.7, sr);
                    }
                }
                let r = self
                    .reverb
                    .process([dry[0] * send, dry[1] * send], self.room);
                for ch in 0..2 {
                    let c = self.rev_svf.process(ch, r[ch], self.rev_mode);
                    y[ch] += c * 1.5;
                    tail = tail.max(c.abs()).max(r[ch].abs());
                }
            }
            // --- Effects without a tail ------------------------------------
            match kind {
                ChannelFx::Noise if a > 0.0 => {
                    if self.counter == 0 {
                        let (fc, mode) = if right {
                            (200.0 * 50f32.powf(a), SvfMode::High)
                        } else {
                            (12_000.0 * (0.025f32).powf(a), SvfMode::Low)
                        };
                        self.noise_mode = mode;
                        self.noise_svf.set(fc, 1.2, sr);
                    }
                    let level = 0.25 * a * a.sqrt();
                    for (ch, v) in y.iter_mut().enumerate() {
                        let n = self.noise();
                        *v += self.noise_svf.process(ch, n, self.noise_mode) * level;
                    }
                }
                ChannelFx::GateCrush if a > 0.0 && !right => {
                    // Sixteenth notes, open in the first half of each.
                    let beat = beat0 + i as f64 * beat_step;
                    let open = (beat * 4.0).rem_euclid(1.0) < 0.5;
                    let g = self.gate.next(if open { 1.0 } else { 1.0 - a });
                    y[0] *= g;
                    y[1] *= g;
                }
                ChannelFx::GateCrush if a > 0.0 => {
                    let bits = 16.0 - 12.0 * a;
                    let steps = 2f32.powf(bits - 1.0);
                    let hold = 1.0 + 15.0 * a * a;
                    self.crush_count += 1.0;
                    if self.crush_count >= hold {
                        self.crush_count -= hold;
                        for (h, v) in self.crush_hold.iter_mut().zip(y.iter()) {
                            *h = (*v * steps).round() / steps;
                        }
                    }
                    let mix = (a * 2.0).min(1.0);
                    for (v, h) in y.iter_mut().zip(self.crush_hold.iter()) {
                        *v += (*h - *v) * mix;
                    }
                }
                ChannelFx::Pitch => {
                    self.vib.push(y);
                    if a > 0.0 {
                        // Left: a slow, deep wobble (2 beats); right: fast
                        // vibrato (¼ beat).
                        let (period, depth_ms) = if right { (0.25, 1.2) } else { (2.0, 4.0) };
                        let period = (period * beat_sec).max(0.02);
                        self.lfo = (self.lfo + 1.0 / (period * sr)).fract();
                        let depth = depth_ms * 0.001 * sr * a;
                        let d = 1.0 + depth * (1.0 + (TAU * self.lfo).sin());
                        let v = self.vib.read(d);
                        let m = (a * 3.0).min(1.0);
                        y[0] += (v[0] - y[0]) * m;
                        y[1] += (v[1] - y[1]) * m;
                    }
                }
                _ => {
                    self.gate.reset(1.0);
                }
            }
            self.counter = (self.counter + 1) % 16;
            *f = y;
        }
        // A tail that fell silent: clear it so the bypass is exact.
        if !sent && tail < SILENT {
            if self.echo_alive {
                self.echo.clear();
                self.echo_lp = [0.0; 2];
                self.echo_hp = [0.0; 2];
                self.echo_alive = false;
            }
            if self.rev_alive {
                self.reverb.clear();
                self.rev_svf.reset();
                self.rev_alive = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn signal(i: usize) -> [f32; 2] {
        let t = i as f32 / SR;
        let v = (TAU * 220.0 * t).sin() * 0.4 + (TAU * 3_300.0 * t).sin() * 0.1;
        [v, v * 0.8]
    }

    /// Run `blocks` blocks of 256 frames; returns the output.
    fn run(
        fx: &mut ColorFx,
        kind: ChannelFx,
        knob: f32,
        from: usize,
        blocks: usize,
    ) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        for b in 0..blocks {
            let mut buf: Vec<[f32; 2]> = (0..256).map(|i| signal(from + b * 256 + i)).collect();
            let beat0 = (from + b * 256) as f64 / (0.5 * SR as f64);
            fx.process(&mut buf, kind, knob, 0.5, beat0, 1.0 / (0.5 * SR as f64));
            out.extend(buf);
        }
        out
    }

    fn rms(x: &[[f32; 2]]) -> f32 {
        (x.iter().map(|f| f[0] * f[0]).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn centre_is_bit_identical_for_every_effect() {
        for kind in ChannelFx::ALL {
            let mut fx = ColorFx::new(SR);
            let out = run(&mut fx, kind, 0.0, 0, 40);
            for (i, f) in out.iter().enumerate() {
                assert_eq!(*f, signal(i), "{kind:?} at {i}");
            }
        }
    }

    #[test]
    fn every_variant_changes_the_sound_and_stays_finite() {
        for kind in &ChannelFx::ALL[1..] {
            for knob in [-0.8f32, 0.8] {
                let mut fx = ColorFx::new(SR);
                let out = run(&mut fx, *kind, knob, 0, 200);
                assert!(out.iter().all(|f| f[0].is_finite() && f[0].abs() < 4.0));
                let diff: f32 = out[24_000..]
                    .iter()
                    .enumerate()
                    .map(|(i, f)| (f[0] - signal(24_000 + i)[0]).abs())
                    .sum::<f32>()
                    / (out.len() - 24_000) as f32;
                assert!(diff > 0.003, "{kind:?} {knob}: difference {diff}");
            }
        }
    }

    #[test]
    fn echo_and_space_ring_out_after_the_knob_returns_and_then_bypass() {
        for kind in [ChannelFx::DubEcho, ChannelFx::Space] {
            let mut fx = ColorFx::new(SR);
            let _ = run(&mut fx, kind, 0.7, 0, 200);
            // Knob back to the centre; the input goes silent too.
            let mut tail = Vec::new();
            for b in 0..2_000 {
                let mut buf = vec![[0.0f32; 2]; 256];
                fx.process(&mut buf, kind, 0.0, 0.5, b as f64, 0.0);
                tail.extend(buf);
            }
            let early = rms(&tail[2_000..12_000]);
            assert!(early > 0.002, "{kind:?}: tail stopped abruptly ({early})");
            assert!(fx.is_idle(), "{kind:?}: bypassed once silent");
            // Bypassed: exactly the dry signal again.
            let out = run(&mut fx, kind, 0.0, 0, 4);
            for (i, f) in out.iter().enumerate() {
                assert_eq!(*f, signal(i), "{kind:?}");
            }
        }
    }

    #[test]
    fn switching_the_effect_keeps_the_echo_tail() {
        let mut fx = ColorFx::new(SR);
        let _ = run(&mut fx, ChannelFx::DubEcho, -0.6, 0, 100);
        let mut buf = vec![[0.0f32; 2]; 4_096];
        fx.process(&mut buf, ChannelFx::Noise, 0.0, 0.5, 0.0, 0.0);
        assert!(rms(&buf) > 0.002, "echo still audible after switching");
    }

    #[test]
    fn gate_follows_the_beat() {
        let mut fx = ColorFx::new(SR);
        // Constant input: the gate shows as the output level per 16th.
        let mut out = Vec::new();
        for b in 0..200 {
            let mut buf = vec![[0.5f32; 2]; 240];
            let beat0 = (b * 240) as f64 / 24_000.0;
            fx.process(
                &mut buf,
                ChannelFx::GateCrush,
                -1.0,
                0.5,
                beat0,
                1.0 / 24_000.0,
            );
            out.extend(buf);
        }
        // 120 BPM: a 16th = 6000 frames; open in its first half.
        let open = out[24_000 + 1_500][0];
        let shut = out[24_000 + 4_500][0];
        assert!(open > 0.45 && shut < 0.05, "open {open}, shut {shut}");
    }
}
