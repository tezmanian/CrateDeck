//! Sampler: 16 slots with short sounds (horns, vocal shots, drum loops),
//! mixed on their own channel.
//!
//! # Real-time rules
//! Samples are decoded and resampled on a background thread and arrive as
//! `Arc<SampleBuffer>` through the command queue. [`Sampler::render`] never
//! allocates, locks or does I/O. Replaced buffers are handed back through the
//! engine's garbage queue. The time-stretchers for synced loops are created
//! up front ([`SYNC_VOICES`]).

use std::sync::Arc;

use crate::params::{SampleMode, SamplerParams, SamplerStatus, SAMPLER_SLOTS};

/// Synced loops that can be stretched at the same time.
pub const SYNC_VOICES: usize = 4;
/// Longest sample accepted (seconds).
pub const MAX_SAMPLE_SECONDS: f64 = 60.0;
/// Fade-out on stop / gate release / retrigger (frames at 48 kHz ≈ 5 ms).
const FADE_OUT: u32 = 240;
/// Fade-in on (re)start (frames).
const FADE_IN: u32 = 48;
/// Largest render block (matches the engine).
const MAX_BLOCK: usize = 1024;

/// A decoded sample (interleaved stereo at the engine sample rate).
#[derive(Debug)]
pub struct SampleBuffer {
    /// Identifier (for the GUI; not used by the audio thread).
    pub id: u64,
    /// Interleaved stereo samples.
    pub samples: Vec<f32>,
}

impl SampleBuffer {
    /// Number of frames.
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    #[inline]
    fn frame(&self, i: usize) -> [f32; 2] {
        let j = i * 2;
        if j + 1 < self.samples.len() {
            [self.samples[j], self.samples[j + 1]]
        } else {
            [0.0; 2]
        }
    }

    /// Linear interpolation; `wrap` reads past the end from the start.
    #[inline]
    fn read(&self, pos: f64, wrap: bool) -> [f32; 2] {
        let n = self.frames();
        if n == 0 {
            return [0.0; 2];
        }
        let p = if wrap { pos.rem_euclid(n as f64) } else { pos };
        if p < 0.0 || (!wrap && p >= n as f64) {
            return [0.0; 2];
        }
        let i = p.floor() as usize;
        let t = (p - i as f64) as f32;
        let a = self.frame(i % n);
        let b = if wrap {
            self.frame((i + 1) % n)
        } else {
            self.frame(i + 1)
        };
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    }
}

/// Tempo reference for synced loops and quantized starts, sampled at the
/// start of a block (before the decks render it).
#[derive(Debug, Clone, Copy)]
pub struct MasterClock {
    /// Fractional beat index of the master deck (0 = first downbeat).
    pub beat: f64,
    /// Output frames per beat at the current playback speed.
    pub frames_per_beat: f64,
    /// Effective tempo in BPM.
    pub bpm: f64,
}

#[derive(Debug, Default)]
struct Slot {
    buffer: Option<Arc<SampleBuffer>>,
    playing: bool,
    pos: f64,
    /// Waiting for a quantized start; `Some(frames)` once scheduled.
    waiting: bool,
    countdown: Option<usize>,
    gain: f32,
    fade_in: u32,
    fade_out: u32,
    restart_after_fade: bool,
    voice: Option<usize>,
}

impl Slot {
    /// Silent at once (no fade).
    fn stop_now(&mut self) {
        self.playing = false;
        self.waiting = false;
        self.countdown = None;
        self.restart_after_fade = false;
        self.fade_in = 0;
        self.fade_out = 0;
        self.pos = 0.0;
        self.voice = None;
    }
}

/// One pre-allocated time-stretcher for a synced loop.
struct Voice {
    stretch: stretch::Stretch,
    latency: usize,
    inp: Vec<f32>,
    out: Vec<f32>,
    pre: Vec<f32>,
    busy: bool,
    primed: bool,
}

/// The sampler state owned by the audio thread.
pub struct Sampler {
    sr: f64,
    slots: Vec<Slot>,
    voices: Vec<Voice>,
    preview: Option<Arc<SampleBuffer>>,
    preview_pos: usize,
    /// Mixed output of one slot (scratch, one block).
    scratch: Vec<[f32; 2]>,
}

impl Sampler {
    /// Create the sampler; allocates everything it will ever need.
    pub fn new(sr: u32) -> Self {
        Self {
            sr: sr as f64,
            slots: (0..SAMPLER_SLOTS).map(|_| Slot::default()).collect(),
            voices: (0..SYNC_VOICES)
                .map(|_| {
                    let stretch = stretch::Stretch::new(2, sr);
                    let latency = stretch.latency();
                    Voice {
                        stretch,
                        latency,
                        inp: vec![0.0; 2 * MAX_BLOCK],
                        out: vec![0.0; 2 * MAX_BLOCK],
                        pre: vec![0.0; 2 * latency.max(1)],
                        busy: false,
                        primed: false,
                    }
                })
                .collect(),
            scratch: vec![[0.0; 2]; MAX_BLOCK],
            preview: None,
            preview_pos: 0,
        }
    }

    /// Take over the loaded samples of `src` (sandbox copy, nothing
    /// playing). Replaced buffers go to `discard`.
    pub fn mirror_from(&mut self, src: &Sampler, mut discard: impl FnMut(Arc<SampleBuffer>)) {
        for (slot, other) in self.slots.iter_mut().zip(&src.slots) {
            if let Some(o) = std::mem::replace(&mut slot.buffer, other.buffer.clone()) {
                discard(o);
            }
            slot.stop_now();
        }
        for v in &mut self.voices {
            v.busy = false;
            v.primed = false;
        }
    }

    /// Drop the loaded samples (the sandbox ended).
    pub fn clear_all(&mut self, mut discard: impl FnMut(Arc<SampleBuffer>)) {
        for slot in &mut self.slots {
            slot.stop_now();
            if let Some(o) = slot.buffer.take() {
                discard(o);
            }
        }
    }

    /// Start (or with `None` stop) the headphone preview. Returns the old

    /// buffer to be freed elsewhere.
    pub fn set_preview(&mut self, buf: Option<Arc<SampleBuffer>>) -> Option<Arc<SampleBuffer>> {
        self.preview_pos = 0;
        std::mem::replace(&mut self.preview, buf)
    }

    /// Add the preview to `out` (the cue bus). Returns a finished buffer to
    /// be freed elsewhere.
    pub fn render_preview(&mut self, out: &mut [[f32; 2]]) -> Option<Arc<SampleBuffer>> {
        let b = self.preview.as_ref()?;
        let n = b.frames();
        for o in out.iter_mut() {
            if self.preview_pos >= n {
                break;
            }
            let f = b.frame(self.preview_pos);
            o[0] += f[0];
            o[1] += f[1];
            self.preview_pos += 1;
        }
        if self.preview_pos >= n {
            return self.preview.take();
        }
        None
    }

    /// Put a sample in a slot (`None` empties it). Returns the old buffer,
    /// which must be freed outside the audio thread.
    pub fn load(
        &mut self,
        slot: usize,
        buffer: Option<Arc<SampleBuffer>>,
    ) -> Option<Arc<SampleBuffer>> {
        let s = self.slots.get_mut(slot)?;
        if let Some(v) = s.voice.take() {
            self.voices[v].busy = false;
        }
        s.playing = false;
        s.waiting = false;
        s.countdown = None;
        s.pos = 0.0;
        std::mem::replace(&mut s.buffer, buffer)
    }

    /// Pad pressed.
    pub fn trigger(&mut self, slot: usize, mode: SampleMode, quantize: bool) {
        let Some(s) = self.slots.get_mut(slot) else {
            return;
        };
        if s.buffer.is_none() {
            return;
        }
        match mode {
            SampleMode::Loop if s.playing || s.waiting => {
                // Second press stops the loop.
                if s.waiting {
                    s.waiting = false;
                    s.countdown = None;
                } else {
                    s.fade_out = FADE_OUT;
                    s.restart_after_fade = false;
                }
            }
            SampleMode::Loop if quantize => {
                s.waiting = true;
                s.countdown = None;
            }
            _ if s.playing && s.fade_out == 0 => {
                // Retrigger: short fade, then from the start.
                s.fade_out = FADE_OUT / 2;
                s.restart_after_fade = true;
            }
            _ => Self::start(s),
        }
    }

    /// Pad released (only gate slots react).
    pub fn release(&mut self, slot: usize, mode: SampleMode) {
        if mode != SampleMode::Gate {
            return;
        }
        if let Some(s) = self.slots.get_mut(slot) {
            if s.playing && s.fade_out == 0 {
                s.fade_out = FADE_OUT;
                s.restart_after_fade = false;
            }
        }
    }

    /// Stop one slot (fade out).
    pub fn stop(&mut self, slot: usize) {
        if let Some(s) = self.slots.get_mut(slot) {
            s.waiting = false;
            s.countdown = None;
            if s.playing && (s.fade_out == 0 || s.restart_after_fade) {
                s.fade_out = FADE_OUT;
                s.restart_after_fade = false;
            }
        }
    }

    /// Stop all slots.
    pub fn stop_all(&mut self) {
        for i in 0..self.slots.len() {
            self.stop(i);
        }
    }

    fn start(s: &mut Slot) {
        s.playing = true;
        s.waiting = false;
        s.countdown = None;
        s.pos = 0.0;
        s.fade_in = FADE_IN;
        s.fade_out = 0;
        s.restart_after_fade = false;
        s.gain = 0.0;
    }

    /// Is any slot audible or about to start?
    pub fn active(&self) -> bool {
        self.slots.iter().any(|s| s.playing || s.waiting)
    }

    /// Render one block into `out` (overwritten).
    pub fn render(
        &mut self,
        out: &mut [[f32; 2]],
        params: &SamplerParams,
        master: Option<MasterClock>,
        quantize: bool,
    ) {
        let n = out.len().min(MAX_BLOCK);
        for f in out.iter_mut() {
            *f = [0.0; 2];
        }
        for k in 0..self.slots.len() {
            let p = &params.slots[k];
            let mode = SampleMode::from_u32(p.mode.get());
            let sync = p.sync.get() && mode == SampleMode::Loop;
            let vol = p.volume.get().clamp(0.0, 1.0);
            // Quantized start: schedule on the next beat (bar for ≥ 4 beats).
            let mut start_at = 0usize;
            {
                let s = &mut self.slots[k];
                if s.waiting {
                    match (master, quantize) {
                        (Some(m), true) if m.frames_per_beat > 1.0 => {
                            if s.countdown.is_none() {
                                let unit = if p.beats.get() >= 4.0 { 4.0 } else { 1.0 };
                                let next = (m.beat / unit).ceil() * unit;
                                let frames = ((next - m.beat) * m.frames_per_beat).round();
                                s.countdown = Some(frames.max(0.0) as usize);
                            }
                        }
                        _ => s.countdown = Some(0),
                    }
                    let c = s.countdown.unwrap_or(0);
                    if c < n {
                        Self::start(s);
                        start_at = c;
                    } else {
                        s.countdown = Some(c - n);
                        continue;
                    }
                }
                if !s.playing {
                    continue;
                }
            }
            // Playback speed: synced loops follow the master tempo.
            let buf = self.slots[k].buffer.clone();
            let Some(buf) = buf else {
                self.slots[k].playing = false;
                continue;
            };
            let len = buf.frames() as f64;
            let rate = match (sync, master) {
                (true, Some(m)) if len > 0.0 && m.bpm > 1.0 => {
                    let source_bpm = p.beats.get().max(0.25) as f64 * 60.0 * self.sr / len;
                    (m.bpm / source_bpm).clamp(0.25, 4.0)
                }
                _ => 1.0,
            };
            let stretched = sync && (rate - 1.0).abs() > 1e-4;
            // Claim / release a stretch voice.
            if stretched && self.slots[k].voice.is_none() {
                if let Some(v) = self.voices.iter().position(|v| !v.busy) {
                    self.voices[v].busy = true;
                    self.voices[v].primed = false;
                    self.slots[k].voice = Some(v);
                }
            } else if !stretched {
                if let Some(v) = self.slots[k].voice.take() {
                    self.voices[v].busy = false;
                }
            }
            let voice = if stretched { self.slots[k].voice } else { None };
            let looping = mode == SampleMode::Loop;
            // Read ahead by the stretcher latency so the output stays on time.
            let ahead = voice
                .map(|v| self.voices[v].latency as f64 * rate)
                .unwrap_or(0.0);
            if let Some(v) = voice {
                let vc = &mut self.voices[v];
                if !vc.primed {
                    vc.stretch.reset();
                    let m = vc.pre.len() / 2;
                    let start = self.slots[k].pos + ahead - m as f64 * rate;
                    for i in 0..m {
                        let fr = buf.read(start + i as f64 * rate, true);
                        vc.pre[2 * i] = fr[0];
                        vc.pre[2 * i + 1] = fr[1];
                    }
                    vc.stretch.set_transpose((1.0 / rate) as f32);
                    vc.stretch.seek(&mut vc.pre, rate);
                    vc.primed = true;
                }
            }
            // Raw (varispeed) samples of this slot for the block.
            let s = &mut self.slots[k];
            let mut ended = false;
            for (i, slot_out) in self.scratch[..n].iter_mut().enumerate() {
                let mut fr = [0.0f32; 2];
                if i >= start_at && !ended {
                    fr = buf.read(s.pos + ahead, looping);
                    s.pos += rate;
                    if s.pos >= len {
                        if looping {
                            s.pos -= len * (s.pos / len).floor();
                        } else if voice.is_none() {
                            ended = true;
                        }
                    }
                }
                *slot_out = fr;
            }
            // Time-stretch (pitch back to normal) for synced loops.
            if let Some(v) = voice {
                let vc = &mut self.voices[v];
                for i in 0..n {
                    vc.inp[2 * i] = self.scratch[i][0];
                    vc.inp[2 * i + 1] = self.scratch[i][1];
                }
                vc.stretch.set_transpose((1.0 / rate) as f32);
                let (inp, o) = (&mut vc.inp[..2 * n], &mut vc.out[..2 * n]);
                vc.stretch.process(inp, o);
                for i in 0..n {
                    self.scratch[i] = [vc.out[2 * i], vc.out[2 * i + 1]];
                }
            }
            // Envelope (fade in/out) and volume, then mix.
            let s = &mut self.slots[k];
            for (i, o) in out.iter_mut().enumerate().take(n) {
                if i < start_at || !s.playing {
                    continue;
                }
                if s.fade_out > 0 {
                    s.gain = s.gain.min(s.fade_out as f32 / FADE_OUT as f32);
                    s.fade_out -= 1;
                    if s.fade_out == 0 {
                        if s.restart_after_fade {
                            Self::start(s);
                        } else {
                            s.playing = false;
                            s.gain = 0.0;
                        }
                    }
                } else if s.fade_in > 0 {
                    s.fade_in -= 1;
                    s.gain = 1.0 - s.fade_in as f32 / FADE_IN as f32;
                } else {
                    s.gain = 1.0;
                }
                let g = s.gain * vol;
                o[0] += self.scratch[i][0] * g;
                o[1] += self.scratch[i][1] * g;
            }
            if ended && !s.restart_after_fade {
                s.playing = false;
                s.fade_out = 0;
            }
            if !s.playing {
                if let Some(v) = s.voice.take() {
                    self.voices[v].busy = false;
                }
            }
        }
    }

    /// Publish slot states for the GUI.
    pub fn publish(&self, st: &SamplerStatus) {
        st.preview_playing.set(self.preview.is_some());
        for (s, out) in self.slots.iter().zip(&st.slots) {
            out.loaded.set(s.buffer.is_some());
            out.playing.set(s.playing);
            out.waiting.set(s.waiting);
            let len = s.buffer.as_ref().map(|b| b.frames()).unwrap_or(0);
            out.position.set(if len > 0 {
                (s.pos / len as f64).clamp(0.0, 1.0) as f32
            } else {
                0.0
            });
        }
    }

    /// Is slot `k` playing (tests)?
    pub fn is_playing(&self, k: usize) -> bool {
        self.slots.get(k).is_some_and(|s| s.playing)
    }

    /// Read position of slot `k` in frames (tests).
    pub fn position(&self, k: usize) -> f64 {
        self.slots.get(k).map(|s| s.pos).unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    fn sine_buffer(frames: usize, freq: f64) -> Arc<SampleBuffer> {
        let mut s = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (std::f64::consts::TAU * freq * i as f64 / SR as f64).sin() as f32 * 0.5;
            s.push(v);
            s.push(v);
        }
        Arc::new(SampleBuffer { id: 1, samples: s })
    }

    fn run(
        s: &mut Sampler,
        p: &SamplerParams,
        m: Option<MasterClock>,
        q: bool,
        frames: usize,
    ) -> Vec<f32> {
        let mut out = Vec::new();
        let mut buf = vec![[0.0f32; 2]; 512];
        let mut done = 0;
        let mut clock = m;
        while done < frames {
            let n = 512.min(frames - done);
            s.render(&mut buf[..n], p, clock, q);
            out.extend(buf[..n].iter().map(|f| f[0]));
            done += n;
            if let Some(c) = clock.as_mut() {
                c.beat += n as f64 / c.frames_per_beat;
            }
        }
        out
    }

    #[test]
    fn one_shot_plays_exactly_once() {
        let p = SamplerParams::default();
        let mut s = Sampler::new(SR);
        // 10 000 frames of 480 Hz = exactly 100 periods.
        assert!(s.load(0, Some(sine_buffer(10_000, 480.0))).is_none());
        s.trigger(0, SampleMode::OneShot, true);
        let out = run(&mut s, &p, None, false, 30_000);
        let last = out.iter().rposition(|v| v.abs() > 1e-4).unwrap();
        assert!((9_950..10_000).contains(&last), "last sound at {last}");
        assert!(out[10_000..].iter().all(|v| *v == 0.0));
        assert!(!s.is_playing(0));
    }

    #[test]
    fn gate_stops_with_a_short_fade() {
        let p = SamplerParams::default();
        p.slots[0].mode.set(SampleMode::Gate as u32);
        let mut s = Sampler::new(SR);
        s.load(0, Some(sine_buffer(48_000, 500.0)));
        s.trigger(0, SampleMode::Gate, true);
        let held = run(&mut s, &p, None, false, 4_800);
        assert!(held[4_000..].iter().any(|v| v.abs() > 0.4));
        s.release(0, SampleMode::Gate);
        let after = run(&mut s, &p, None, false, 4_800);
        // Fades within FADE_OUT frames, no hard cut.
        assert!(after[(FADE_OUT as usize + 2)..].iter().all(|v| *v == 0.0));
        let steps = held.iter().chain(&after).collect::<Vec<_>>();
        let max_step = steps
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(max_step < 0.06, "click {max_step}");
        assert!(!s.is_playing(0));
    }

    #[test]
    fn loop_is_seamless() {
        let p = SamplerParams::default();
        p.slots[0].mode.set(SampleMode::Loop as u32);
        let mut s = Sampler::new(SR);
        // 4 800 frames of 500 Hz = 50 whole periods: seamless loop material.
        s.load(0, Some(sine_buffer(4_800, 500.0)));
        s.trigger(0, SampleMode::Loop, false);
        let out = run(&mut s, &p, None, false, 48_000);
        let max_step = out[100..]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        // A 500 Hz sine at 0.5 changes by ≤ 0.033 per sample.
        assert!(max_step < 0.035, "step {max_step} at the loop boundary");
        assert!(s.is_playing(0));
        // Second press stops it.
        s.trigger(0, SampleMode::Loop, false);
        run(&mut s, &p, None, false, 1_000);
        assert!(!s.is_playing(0));
    }

    #[test]
    fn quantized_loop_waits_for_the_next_beat() {
        let p = SamplerParams::default();
        p.slots[0].mode.set(SampleMode::Loop as u32);
        p.slots[0].beats.set(1.0);
        let mut s = Sampler::new(SR);
        s.load(0, Some(sine_buffer(24_000, 500.0)));
        // Master at 120 BPM (24 000 frames per beat), currently at beat 3.3.
        let m = MasterClock {
            beat: 3.3,
            frames_per_beat: 24_000.0,
            bpm: 120.0,
        };
        s.trigger(0, SampleMode::Loop, true);
        let out = run(&mut s, &p, Some(m), true, 40_000);
        let first = out.iter().position(|v| *v != 0.0).unwrap();
        // Next beat (4.0) is 0.7 beats = 16 800 frames away; the first
        // sample of the sine is 0, so sound shows one frame later.
        assert!((first as i64 - 16_801).abs() <= 1, "started at {first}");
    }

    #[test]
    fn synced_loop_follows_the_master_tempo() {
        let p = SamplerParams::default();
        p.slots[0].mode.set(SampleMode::Loop as u32);
        p.slots[0].sync.set(true);
        p.slots[0].beats.set(4.0);
        let mut s = Sampler::new(SR);
        // 4 beats at 120 BPM = 2 s.
        s.load(0, Some(sine_buffer(96_000, 440.0)));
        let m = MasterClock {
            beat: 0.0,
            frames_per_beat: 60.0 / 126.0 * SR as f64,
            bpm: 126.0,
        };
        s.trigger(0, SampleMode::Loop, false);
        // Count frames until the read position wraps once.
        let mut buf = vec![[0.0f32; 2]; 64];
        let mut frames = 0usize;
        let mut last = 0.0;
        loop {
            s.render(&mut buf, &p, Some(m), false);
            let pos = s.position(0);
            if pos < last {
                // Interpolate the exact wrap inside this block.
                let rate = 126.0 / 120.0;
                let over = pos / rate;
                frames += 64 - over.round() as usize;
                break;
            }
            last = pos;
            frames += 64;
            assert!(frames < 200_000);
        }
        let expected = 4.0 * 60.0 / 126.0 * SR as f64;
        assert!(
            (frames as f64 - expected).abs() < 2.0,
            "{frames} vs {expected}"
        );
        // Pitch stays (Signalsmith): ~440 Hz.
        let out = run(&mut s, &p, Some(m), false, 48_000);
        let zc = out.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        assert!((zc as f32 - 440.0).abs() < 8.0, "{zc} Hz");
    }

    #[test]
    fn retrigger_restarts_one_shot() {
        let p = SamplerParams::default();
        let mut s = Sampler::new(SR);
        s.load(0, Some(sine_buffer(48_000, 500.0)));
        s.trigger(0, SampleMode::OneShot, false);
        run(&mut s, &p, None, false, 10_000);
        assert!(s.position(0) > 9_000.0);
        s.trigger(0, SampleMode::OneShot, false);
        run(&mut s, &p, None, false, 1_000);
        assert!(s.position(0) < 1_000.0, "restarted: {}", s.position(0));
        assert!(s.is_playing(0));
    }
}

#[cfg(test)]
mod cost {
    //! `cargo test --release -p core-audio sampler::cost -- --ignored --nocapture`
    use super::*;

    #[test]
    #[ignore]
    fn four_synced_loops() {
        let sr = 48_000u32;
        let p = SamplerParams::default();
        let mut s = Sampler::new(sr);
        for (k, sp) in p.slots.iter().enumerate().take(4) {
            let n = 96_000;
            let samples = (0..n * 2)
                .map(|i| ((i / 2) as f32 * 0.03 * (k + 1) as f32).sin() * 0.3)
                .collect();
            s.load(
                k,
                Some(Arc::new(SampleBuffer {
                    id: k as u64,
                    samples,
                })),
            );
            sp.mode.set(SampleMode::Loop as u32);
            sp.sync.set(true);
            sp.beats.set(4.0);
            s.trigger(k, SampleMode::Loop, false);
        }
        let mut clock = MasterClock {
            beat: 0.0,
            frames_per_beat: 60.0 / 126.0 * sr as f64,
            bpm: 126.0,
        };
        let mut buf = vec![[0.0f32; 2]; 512];
        let secs = 20;
        let t0 = std::time::Instant::now();
        for _ in 0..(secs * sr as usize / 512) {
            s.render(&mut buf, &p, Some(clock), false);
            clock.beat += 512.0 / clock.frames_per_beat;
        }
        let t = t0.elapsed().as_secs_f64();
        eprintln!(
            "4 synced loops (120 → 126 BPM): {:.2} % of one core",
            t / secs as f64 * 100.0
        );
    }
}
