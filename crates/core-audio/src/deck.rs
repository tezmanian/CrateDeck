//! Audio-thread state of one deck: transport, cue logic, hot cues, loops,
//! varispeed playback with optional keylock, and the channel strip DSP.

use std::sync::Arc;

use crate::dsp::{hermite, PitchShifter, Smoother, SweepFilter, ThreeBandEq};
use crate::params::{DeckParams, DeckStatus};
use crate::track::{StemBuffers, TrackBuffer};
use crate::HOT_CUES;

/// Frames used to crossfade jumps (hot cues, loops, seeks) to avoid clicks.
const JUMP_FADE: u32 = 96;

/// The deck as seen by the audio thread.
pub struct Deck {
    /// Loaded track.
    pub track: Option<Arc<TrackBuffer>>,
    /// Separated stems of the loaded track.
    stems: Option<Arc<StemBuffers>>,
    stem_gain: [Smoother; 4],
    sr: f64,
    /// Play position in frames (fractional).
    pub pos: f64,
    /// Transport running.
    pub playing: bool,
    cue_point: f64,
    cue_held: bool,
    cue_latched: bool,
    hot_cues: [f64; HOT_CUES],
    loop_in: f64,
    loop_out: f64,
    loop_active: bool,
    /// Track tempo (0 = unknown).
    pub bpm: f64,
    /// First beat in frames.
    grid_offset: f64,
    /// Sync lock.
    pub sync: bool,
    /// Current tempo ratio.
    pub tempo: f64,
    eq: ThreeBandEq,
    filter: SweepFilter,
    shifter: PitchShifter,
    // High-quality keylock (Signalsmith Stretch) and its block buffers.
    stretch: stretch::Stretch,
    st_in: Vec<f32>,
    st_out: Vec<f32>,
    st_pre: Vec<f32>,
    st_latency: usize,
    st_active: bool,
    st_fade: f32,
    /// Stem peak levels since the last publish (vocals, drums, bass, melody).
    stem_peak: [f32; 4],
    meter_tick: u32,
    gain: Smoother,
    run: Smoother,
    fade_pos: f64,
    fade_left: u32,
    cue_rev: u64,
    /// Playback rate used in the last render (for GUI extrapolation).
    last_rate: f64,
}

impl Deck {
    /// Create an empty deck for a sample rate.
    pub fn new(sr: u32) -> Self {
        // High-quality keylock engine (allocates here, never on the audio thread).
        let hq = stretch::Stretch::new(2, sr);
        let st_latency = hq.latency();
        let srf = sr as f32;
        Self {
            track: None,
            stems: None,
            stem_gain: [Smoother::new(1.0, 8.0, srf); 4],
            sr: sr as f64,
            pos: 0.0,
            playing: false,
            cue_point: 0.0,
            cue_held: false,
            cue_latched: false,
            hot_cues: [-1.0; HOT_CUES],
            loop_in: -1.0,
            loop_out: -1.0,
            loop_active: false,
            bpm: 0.0,
            grid_offset: 0.0,
            sync: false,
            tempo: 1.0,
            eq: ThreeBandEq::new(srf),
            filter: SweepFilter::new(srf),
            shifter: PitchShifter::new(srf),
            stretch: hq,
            st_in: vec![0.0; 2 * 1024],
            st_out: vec![0.0; 2 * 1024],
            st_pre: vec![0.0; 2 * st_latency.max(1)],
            st_latency,
            st_active: false,
            st_fade: 0.0,
            stem_peak: [0.0; 4],
            meter_tick: 0,
            gain: Smoother::new(1.0, 10.0, srf),
            run: Smoother::new(0.0, 2.0, srf),
            fade_pos: 0.0,
            fade_left: 0,
            cue_rev: 0,
            last_rate: 1.0,
        }
    }

    fn frames(&self) -> f64 {
        self.track
            .as_ref()
            .map(|t| t.frames() as f64)
            .unwrap_or(0.0)
    }

    /// Length of one beat in frames (120 BPM if unknown).
    pub fn beat_len(&self) -> f64 {
        let bpm = if self.bpm > 1.0 { self.bpm } else { 120.0 };
        60.0 * self.sr / bpm
    }

    /// Beat phase 0..1 at a position.
    pub fn beat_phase_at(&self, pos: f64) -> f64 {
        ((pos - self.grid_offset) / self.beat_len()).rem_euclid(1.0)
    }

    /// Current beat phase.
    pub fn beat_phase(&self) -> f64 {
        self.beat_phase_at(self.pos)
    }

    /// Nearest beat to a position.
    pub fn nearest_beat(&self, pos: f64) -> f64 {
        let bl = self.beat_len();
        self.grid_offset + ((pos - self.grid_offset) / bl).round() * bl
    }

    /// Effective BPM (track BPM × tempo).
    pub fn effective_bpm(&self) -> f64 {
        self.bpm * self.tempo
    }

    fn bump_cues(&mut self) {
        self.cue_rev = self.cue_rev.wrapping_add(1);
    }

    /// Jump with a short crossfade.
    pub fn jump(&mut self, to: f64) {
        let to = to.clamp(0.0, self.frames().max(0.0));
        if self.run.value() > 0.0001 {
            self.fade_pos = self.pos;
            self.fade_left = JUMP_FADE;
        }
        self.pos = to;
    }

    /// Jump but keep the beat phase (quantized jump while playing).
    pub fn jump_quantized(&mut self, to: f64, quantize: bool) {
        if quantize && self.playing && self.bpm > 0.0 {
            let bl = self.beat_len();
            let mut d = self.beat_phase() - self.beat_phase_at(to);
            if d > 0.5 {
                d -= 1.0;
            } else if d < -0.5 {
                d += 1.0;
            }
            self.jump(to + d * bl);
        } else {
            self.jump(to);
        }
    }

    fn snap(&self, pos: f64, quantize: bool) -> f64 {
        if quantize && self.bpm > 0.0 {
            self.nearest_beat(pos).max(0.0)
        } else {
            pos
        }
    }

    // ----- commands ---------------------------------------------------------

    /// Load a track.
    #[allow(clippy::too_many_arguments)]
    pub fn load(
        &mut self,
        track: Arc<TrackBuffer>,
        bpm: f64,
        grid_offset: f64,
        cue_point: f64,
        hot_cues: [Option<f64>; HOT_CUES],
        start_at: f64,
        play: bool,
    ) -> Option<Arc<TrackBuffer>> {
        let old = self.track.replace(track);
        self.bpm = bpm;
        self.grid_offset = grid_offset * self.sr;
        self.cue_point = cue_point * self.sr;
        for (h, c) in self.hot_cues.iter_mut().zip(hot_cues) {
            *h = c.map(|s| s * self.sr).unwrap_or(-1.0);
        }
        self.loop_in = -1.0;
        self.loop_out = -1.0;
        self.loop_active = false;
        self.pos = start_at * self.sr;
        self.playing = play;
        self.cue_held = false;
        self.cue_latched = false;
        self.fade_left = 0;
        self.run.reset(if play { 1.0 } else { 0.0 });
        self.shifter.reset();
        self.bump_cues();
        old
    }

    /// Remove the track.
    pub fn eject(&mut self) -> Option<Arc<TrackBuffer>> {
        self.playing = false;
        self.pos = 0.0;
        self.bpm = 0.0;
        self.sync = false;
        self.loop_active = false;
        self.hot_cues = [-1.0; HOT_CUES];
        self.bump_cues();
        self.run.reset(0.0);
        self.track.take()
    }

    /// Update the beatgrid.
    /// Ignored (returns `false`) if another track is loaded. Running loops keep
    /// their length in frames; only new loops use the new grid.
    pub fn set_beatgrid(&mut self, track_id: u64, bpm: f64, grid_offset: f64) -> bool {
        if self.track.as_ref().is_some_and(|t| t.id == track_id) {
            self.bpm = bpm;
            self.grid_offset = grid_offset * self.sr;
            true
        } else {
            false
        }
    }

    /// Start playback.
    pub fn play(&mut self) {
        if self.track.is_some() {
            if self.cue_held {
                self.cue_latched = true;
            }
            self.playing = true;
        }
    }

    /// Stop playback.
    pub fn pause(&mut self) {
        self.playing = false;
        self.cue_held = false;
        self.cue_latched = false;
    }

    /// CDJ style cue button press.
    pub fn cue_down(&mut self, quantize: bool) {
        if self.track.is_none() {
            return;
        }
        if self.playing && !self.cue_held {
            // Back to the cue point and stop.
            self.playing = false;
            self.jump(self.cue_point);
        } else if !self.playing {
            if (self.pos - self.cue_point).abs() > 1.0 {
                // Paused somewhere else: this becomes the new cue point.
                self.cue_point = self.snap(self.pos, quantize);
                self.jump(self.cue_point);
                self.bump_cues();
            } else {
                // Paused on the cue point: preview while held.
                self.cue_held = true;
                self.cue_latched = false;
                self.playing = true;
            }
        }
    }

    /// CDJ style cue button release.
    pub fn cue_up(&mut self) {
        if self.cue_held {
            self.cue_held = false;
            if !self.cue_latched {
                self.playing = false;
                self.jump(self.cue_point);
            }
            self.cue_latched = false;
        }
    }

    /// Hot cue pad.
    pub fn hot_cue(&mut self, index: usize, quantize: bool) {
        if self.track.is_none() || index >= HOT_CUES {
            return;
        }
        let h = self.hot_cues[index];
        if h < 0.0 {
            self.hot_cues[index] = self.snap(self.pos, quantize);
            self.bump_cues();
        } else {
            self.jump_quantized(h, quantize);
            if !self.playing {
                self.playing = true;
            }
        }
    }

    /// Delete a hot cue.
    pub fn delete_hot_cue(&mut self, index: usize) {
        if index < HOT_CUES {
            self.hot_cues[index] = -1.0;
            self.bump_cues();
        }
    }

    /// Auto loop toggle.
    pub fn auto_loop(&mut self, beats: f64, quantize: bool) {
        if self.track.is_none() {
            return;
        }
        let len = beats * self.beat_len();
        if self.loop_active && ((self.loop_out - self.loop_in) - len).abs() < 1.0 {
            self.loop_active = false;
            return;
        }
        let start = if quantize && self.bpm > 0.0 {
            // Start on the beat we are in (floor) for short loops, the
            // nearest beat otherwise.
            let bl = self.beat_len();
            let k = ((self.pos - self.grid_offset) / bl).floor();
            self.grid_offset + k * bl
        } else {
            self.pos
        };
        self.loop_in = start.max(0.0);
        self.loop_out = self.loop_in + len;
        self.loop_active = true;
        if self.pos >= self.loop_out {
            let l = self.loop_out - self.loop_in;
            self.pos = self.loop_in + (self.pos - self.loop_in).rem_euclid(l);
        }
    }

    /// Manual loop in.
    pub fn loop_in(&mut self, quantize: bool) {
        if self.track.is_some() {
            self.loop_in = self.snap(self.pos, quantize);
            self.loop_out = -1.0;
            self.loop_active = false;
        }
    }

    /// Manual loop out.
    pub fn loop_out(&mut self, quantize: bool) {
        if self.track.is_some() && self.loop_in >= 0.0 {
            let out = self.snap(self.pos, quantize);
            if out > self.loop_in + 16.0 {
                self.loop_out = out;
                self.loop_active = true;
                if self.pos >= out {
                    self.jump(self.loop_in);
                }
            }
        }
    }

    /// Exit or re-enable the loop.
    pub fn reloop_exit(&mut self) {
        if self.loop_active {
            self.loop_active = false;
        } else if self.loop_in >= 0.0 && self.loop_out > self.loop_in {
            self.loop_active = true;
            if self.pos > self.loop_out || self.pos < self.loop_in {
                self.jump(self.loop_in);
            }
        }
    }

    /// Change loop length by a factor (0.5 or 2).
    pub fn scale_loop(&mut self, factor: f64) {
        if self.loop_in < 0.0 || self.loop_out <= self.loop_in {
            return;
        }
        let len = (self.loop_out - self.loop_in) * factor;
        let min = self.beat_len() / 32.0 - 1.0;
        if len < min || len > self.beat_len() * 64.0 {
            return;
        }
        self.loop_out = self.loop_in + len;
        if self.loop_active && self.pos >= self.loop_out {
            self.pos = self.loop_in + (self.pos - self.loop_in).rem_euclid(len);
        }
    }

    /// Beat jump (moves an active loop along).
    pub fn beat_jump(&mut self, beats: f64) {
        if self.track.is_none() {
            return;
        }
        let d = beats * self.beat_len();
        if self.loop_active {
            self.loop_in += d;
            self.loop_out += d;
        }
        self.jump(self.pos + d);
    }

    /// Align the beat phase with a leader phase.
    pub fn align_phase(&mut self, leader_phase: f64) {
        if self.bpm <= 0.0 {
            return;
        }
        let mut d = leader_phase - self.beat_phase();
        if d > 0.5 {
            d -= 1.0;
        } else if d < -0.5 {
            d += 1.0;
        }
        self.jump(self.pos + d * self.beat_len());
    }

    // ----- rendering --------------------------------------------------------

    #[inline]
    fn read(&self, track: &TrackBuffer, pos: f64) -> [f32; 2] {
        let i = pos.floor();
        let t = (pos - i) as f32;
        let i = i as isize;
        let a = track.frame(i - 1);
        let b = track.frame(i);
        let c = track.frame(i + 1);
        let d = track.frame(i + 2);
        [
            hermite(a[0], b[0], c[0], d[0], t),
            hermite(a[1], b[1], c[1], d[1], t),
        ]
    }

    #[inline]
    fn read_stem(buf: &[i16], pos: f64) -> [f32; 2] {
        let i = pos.floor();
        let t = (pos - i) as f32;
        let i = i as isize;
        let a = StemBuffers::frame(buf, i - 1);
        let b = StemBuffers::frame(buf, i);
        let c = StemBuffers::frame(buf, i + 1);
        let d = StemBuffers::frame(buf, i + 2);
        [
            hermite(a[0], b[0], c[0], d[0], t),
            hermite(a[1], b[1], c[1], d[1], t),
        ]
    }

    /// Read a frame, mixing the stems with gains (vocals, drums, bass,
    /// melody). Melody is the residual so unity gains give the original.
    #[inline]
    fn read_mix(
        &self,
        track: &TrackBuffer,
        stems: Option<&StemBuffers>,
        pos: f64,
        g: [f32; 4],
    ) -> [f32; 2] {
        let o = self.read(track, pos);
        let Some(st) = stems else { return o };
        let v = Self::read_stem(&st.vocals, pos);
        let d = Self::read_stem(&st.drums, pos);
        let b = Self::read_stem(&st.bass, pos);
        let mut out = [0.0; 2];
        for ch in 0..2 {
            let other = o[ch] - v[ch] - d[ch] - b[ch];
            out[ch] = v[ch] * g[0] + d[ch] * g[1] + b[ch] * g[2] + other * g[3];
        }
        out
    }

    /// Attach stems (only if they belong to the loaded track). Returns the
    /// buffer to free elsewhere (the old stems, or the new ones if rejected).
    pub fn set_stems(&mut self, stems: Arc<StemBuffers>) -> Option<Arc<StemBuffers>> {
        if self.track.as_ref().is_some_and(|t| t.id == stems.track_id) {
            self.stems.replace(stems)
        } else {
            Some(stems)
        }
    }

    /// Remove the stems (on load/eject).
    pub fn take_stems(&mut self) -> Option<Arc<StemBuffers>> {
        self.stems.take()
    }

    /// Are stems available for the loaded track?
    pub fn has_stems(&self) -> bool {
        self.stems.is_some()
    }

    /// Render `out.len()` stereo frames of the channel strip (pre-fader).
    ///
    /// `rate` is the playback speed (tempo × bend).
    pub fn render(
        &mut self,
        out: &mut [[f32; 2]],
        params: &DeckParams,
        rate: f64,
        hq_keylock: bool,
    ) {
        self.last_rate = rate;
        self.stem_peak = [0.0; 4];
        // High-quality keylock (Signalsmith Stretch) works on blocks and has
        // a latency. To stay on the beat, the track is read ahead by that
        // latency (× rate), so the stretched output lines up with `pos`.
        let keylock_on = params.keylock.get() && rate > 0.5;
        let use_hq = hq_keylock && keylock_on && out.len() * 2 <= self.st_in.len();
        let ahead = if use_hq {
            self.st_latency as f64 * rate
        } else {
            0.0
        };
        if use_hq && !self.st_active {
            // (Re)start: pre-roll the stretcher with the audio just before the
            // read position so it outputs sound at once (no latency gap).
            self.stretch.reset();
            if let Some(t) = self.track.as_deref() {
                let n = self.st_pre.len() / 2;
                let start = self.pos + ahead - n as f64 * rate;
                for i in 0..n {
                    let fr = self.read(t, start + i as f64 * rate);
                    self.st_pre[2 * i] = fr[0];
                    self.st_pre[2 * i + 1] = fr[1];
                }
                self.stretch.set_transpose((1.0 / rate) as f32);
                self.stretch.seek(&mut self.st_pre, rate);
            }
            self.st_fade = 0.0;
        }
        self.st_active = use_hq;
        let Some(track) = self.track.clone() else {
            out.iter_mut().for_each(|f| *f = [0.0; 2]);
            return;
        };
        // NOTE: `clone` of an Arc is an atomic increment, not an allocation;
        // the matching decrement at the end of this function never frees the
        // buffer because `self.track` still holds a reference.
        let frames = track.frames() as f64;
        let keylock = params.keylock.get();
        let gain_target = params.gain.get();
        let kills = [
            params.kill[0].get(),
            params.kill[1].get(),
            params.kill[2].get(),
        ];
        let eq_targets = [
            if kills[0] { 0.0 } else { params.eq[0].get() },
            if kills[1] { 0.0 } else { params.eq[1].get() },
            if kills[2] { 0.0 } else { params.eq[2].get() },
        ];
        let filter = params.filter.get();
        let ratio = (1.0 / rate.max(0.05)) as f32;
        let stems = self.stems.clone();
        let stem_targets: [f32; 4] = std::array::from_fn(|i| params.stems[i].get());
        for f in out.iter_mut() {
            let run = self.run.next(if self.playing { 1.0 } else { 0.0 });
            // Smoothed stem gains (click-free muting).
            let mut g = [1.0f32; 4];
            for (i, gi) in g.iter_mut().enumerate() {
                *gi = self.stem_gain[i].next(stem_targets[i]);
            }
            // Stem level meters (every 16th frame is plenty for a display).
            if let (Some(sb), true) = (
                stems.as_deref(),
                self.meter_tick.is_multiple_of(16) && run > 0.0001,
            ) {
                let p = self.pos;
                let v = Self::read_stem(&sb.vocals, p);
                let dr = Self::read_stem(&sb.drums, p);
                let b = Self::read_stem(&sb.bass, p);
                let o = self.read(&track, p);
                let m = [o[0] - v[0] - dr[0] - b[0], o[1] - v[1] - dr[1] - b[1]];
                for (k, x) in [v, dr, b, m].iter().enumerate() {
                    let lvl = x[0].abs().max(x[1].abs()) * g[k];
                    self.stem_peak[k] = self.stem_peak[k].max(lvl);
                }
            }
            self.meter_tick = self.meter_tick.wrapping_add(1);
            let use_stems = stems.is_some() && g.iter().any(|x| (x - 1.0).abs() > 1e-4);
            let st = if use_stems { stems.as_deref() } else { None };
            let mut s = [0.0f32; 2];
            if run > 0.0001 {
                let p = self.ahead_pos(self.pos, ahead);
                s = self.read_mix(&track, st, p, g);
                if self.fade_left > 0 {
                    let t = self.fade_left as f32 / JUMP_FADE as f32;
                    let fp = self.ahead_pos(self.fade_pos, ahead);
                    let o = self.read_mix(&track, st, fp, g);
                    s[0] = s[0] * (1.0 - t) + o[0] * t;
                    s[1] = s[1] * (1.0 - t) + o[1] * t;
                    self.fade_pos += rate;
                    self.fade_left -= 1;
                }
                s[0] *= run;
                s[1] *= run;
                self.pos += rate;
                if self.loop_active && self.pos >= self.loop_out && self.loop_out > self.loop_in {
                    let len = self.loop_out - self.loop_in;
                    // Seamless wrap: no fade needed inside a loop.
                    self.pos -= len * ((self.pos - self.loop_in) / len).floor();
                }
                if self.pos >= frames {
                    self.pos = frames;
                    self.playing = false;
                    self.cue_held = false;
                }
                if self.pos < 0.0 {
                    self.pos = 0.0;
                }
            }
            // Simple keylock (fallback): per-sample delay-line shifter.
            // No keylock while scratching / playing backwards.
            if keylock && !use_hq && rate > 0.5 && (ratio - 1.0).abs() > 1e-4 {
                self.shifter.process(&mut s, ratio);
            }
            *f = s;
        }
        // High-quality keylock: transpose the whole block by 1/rate.
        if use_hq {
            let n = out.len();
            for (i, f) in out.iter().enumerate() {
                self.st_in[2 * i] = f[0];
                self.st_in[2 * i + 1] = f[1];
            }
            self.stretch.set_transpose(ratio);
            let (inp, outp) = (&mut self.st_in[..2 * n], &mut self.st_out[..2 * n]);
            self.stretch.process(inp, outp);
            // Short fade-in after (re)starting the stretcher.
            for (i, f) in out.iter_mut().enumerate() {
                self.st_fade = (self.st_fade + 1.0 / 256.0).min(1.0);
                let w = self.st_fade;
                f[0] = self.st_out[2 * i] * w;
                f[1] = self.st_out[2 * i + 1] * w;
            }
        }
        // Channel strip: trim, EQ, filter.
        for f in out.iter_mut() {
            let mut s = *f;
            let g = self.gain.next(gain_target);
            s[0] *= g;
            s[1] *= g;
            self.eq.process(&mut s, eq_targets);
            self.filter.process(&mut s, filter);
            *f = s;
        }
    }

    /// Position `off` frames ahead of `pos`, wrapped into an active loop.
    #[inline]
    fn ahead_pos(&self, pos: f64, off: f64) -> f64 {
        let p = pos + off;
        if off > 0.0 && self.loop_active && self.loop_out > self.loop_in && p >= self.loop_out {
            let len = self.loop_out - self.loop_in;
            self.loop_in + (p - self.loop_in).rem_euclid(len)
        } else {
            p
        }
    }

    /// Publish the transport state for the GUI.
    pub fn publish(&self, st: &DeckStatus, stamp_ns: u64) {
        let sr = self.sr;
        st.track_id
            .set(self.track.as_ref().map(|t| t.id).unwrap_or(0));
        let speed = if self.playing { self.last_rate } else { 0.0 };
        st.write_position(self.pos / sr, stamp_ns, speed);
        st.duration.set(self.frames() / sr);
        st.playing.set(self.playing);
        st.tempo.set(self.tempo);
        st.bpm.set(self.effective_bpm());
        st.cue_point.set(self.cue_point / sr);
        for (a, h) in st.hot_cues.iter().zip(self.hot_cues) {
            a.set(if h < 0.0 { -1.0 } else { h / sr });
        }
        st.loop_in.set(if self.loop_in < 0.0 {
            -1.0
        } else {
            self.loop_in / sr
        });
        st.loop_out.set(if self.loop_out < 0.0 {
            -1.0
        } else {
            self.loop_out / sr
        });
        st.loop_active.set(self.loop_active);
        st.sync.set(self.sync);
        st.cue_revision.set(self.cue_rev);
        st.stems_ready.set(self.stems.is_some());
        for (a, v) in st.stem_peak.iter().zip(self.stem_peak) {
            a.fetch_max(v);
        }
        st.beat_phase.set(if self.bpm > 0.0 {
            self.beat_phase() as f32
        } else {
            0.0
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck_with_track(secs: f64, bpm: f64) -> Deck {
        let sr = 48_000;
        let mut d = Deck::new(sr);
        let n = (secs * sr as f64) as usize;
        let samples: Vec<f32> = (0..n * 2).map(|i| ((i / 2) as f32 * 0.01).sin()).collect();
        d.load(
            Arc::new(TrackBuffer::new(7, samples, sr)),
            bpm,
            0.0,
            0.0,
            [None; HOT_CUES],
            0.0,
            false,
        );
        d
    }

    fn run(d: &mut Deck, frames: usize) {
        let p = DeckParams::default();
        let mut buf = vec![[0.0f32; 2]; frames];
        d.render(&mut buf, &p, 1.0, true);
    }

    #[test]
    fn cdj_cue_behaviour() {
        let mut d = deck_with_track(10.0, 120.0);
        // Move while paused, press cue → becomes new cue point.
        d.pos = 48_000.0;
        d.cue_down(false);
        assert!(!d.playing);
        assert_eq!(d.cue_point, 48_000.0);
        // Press again on the cue point → preview while held.
        d.cue_down(false);
        assert!(d.playing);
        run(&mut d, 4800);
        d.cue_up();
        assert!(!d.playing);
        assert_eq!(d.pos, 48_000.0);
        // Play, then cue → back to cue and stop.
        d.play();
        run(&mut d, 4800);
        d.cue_down(false);
        assert!(!d.playing);
        assert_eq!(d.pos, 48_000.0);
        // Hold cue + press play → keeps playing after release.
        d.cue_down(false);
        d.play();
        d.cue_up();
        assert!(d.playing);
    }

    #[test]
    fn hot_cues_set_and_jump() {
        let mut d = deck_with_track(10.0, 120.0);
        d.pos = 24_000.0;
        d.hot_cue(0, false);
        assert_eq!(d.hot_cues[0], 24_000.0);
        d.pos = 100_000.0;
        d.hot_cue(0, false);
        assert_eq!(d.pos, 24_000.0);
        assert!(d.playing);
        d.delete_hot_cue(0);
        assert!(d.hot_cues[0] < 0.0);
    }

    #[test]
    fn auto_loop_wraps() {
        let mut d = deck_with_track(10.0, 120.0);
        d.play();
        d.auto_loop(1.0, true); // one beat = 0.5 s = 24 000 frames
        assert!(d.loop_active);
        assert_eq!(d.loop_in, 0.0);
        assert_eq!(d.loop_out, 24_000.0);
        run(&mut d, 60_000);
        assert!(d.pos < 24_000.0);
        d.scale_loop(0.5);
        assert_eq!(d.loop_out, 12_000.0);
        d.scale_loop(2.0);
        d.scale_loop(2.0);
        assert_eq!(d.loop_out, 48_000.0);
        d.reloop_exit();
        assert!(!d.loop_active);
    }

    #[test]
    fn beat_jump_and_quantize() {
        let mut d = deck_with_track(20.0, 120.0);
        d.pos = 10_000.0;
        d.beat_jump(4.0);
        assert_eq!(d.pos, 10_000.0 + 4.0 * 24_000.0);
        assert_eq!(d.nearest_beat(13_000.0), 24_000.0);
        d.pos = 30_000.0;
        d.hot_cue(1, true);
        assert_eq!(d.hot_cues[1], 24_000.0);
    }

    #[test]
    fn stops_at_end() {
        let mut d = deck_with_track(0.1, 120.0);
        d.play();
        run(&mut d, 10_000);
        assert!(!d.playing);
    }

    #[test]
    fn phase_alignment() {
        let mut d = deck_with_track(20.0, 120.0);
        d.pos = 30_000.0; // phase 0.25
        d.align_phase(0.5);
        assert!((d.beat_phase() - 0.5).abs() < 1e-9);
    }
}

#[cfg(test)]
mod keylock_tests {
    use super::*;

    fn zero_cross_freq(sig: &[f32], sr: f32) -> f32 {
        let n = sig.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        n as f32 / (sig.len() as f32 / sr)
    }

    /// Track: 440 Hz tone with a loud click at 2.0 s.
    fn deck() -> Deck {
        let sr = 48_000;
        let n = sr as usize * 6;
        let mut s = Vec::with_capacity(n * 2);
        for i in 0..n {
            let mut v = (std::f32::consts::TAU * 440.0 * i as f32 / sr as f32).sin() * 0.3;
            if (96_000..96_040).contains(&i) {
                v = 0.95;
            }
            s.push(v);
            s.push(v);
        }
        let mut d = Deck::new(sr);
        d.load(
            Arc::new(TrackBuffer::new(1, s, sr)),
            120.0,
            0.0,
            0.0,
            [None; HOT_CUES],
            0.0,
            true,
        );
        d
    }

    fn render(d: &mut Deck, p: &DeckParams, rate: f64, hq: bool, secs: f32) -> Vec<f32> {
        let mut out = Vec::new();
        let mut buf = vec![[0.0f32; 2]; 480];
        for _ in 0..(secs * 100.0) as usize {
            d.render(&mut buf, p, rate, hq);
            out.extend(buf.iter().map(|f| f[0]));
        }
        out
    }

    #[test]
    fn hq_keylock_keeps_pitch_and_timing() {
        let p = DeckParams::default();
        p.keylock.set(true);
        let mut d = deck();
        let out = render(&mut d, &p, 1.1, true, 2.5);
        // Pitch stays at 440 Hz although the deck runs 10 % faster.
        let f = zero_cross_freq(&out[9_600..48_000], 48_000.0);
        assert!((f - 440.0).abs() < 6.0, "pitch {f} Hz");
        // The click (track time 2.0 s) is heard when the playhead gets there:
        // 2.0 s / 1.1 = 1.818 s of output – latency is compensated.
        let peak = out
            .iter()
            .enumerate()
            .skip(48_000)
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .map(|(i, _)| i)
            .unwrap();
        let expected = (96_000.0 / 1.1) as usize;
        let err_ms = (peak as f64 - expected as f64).abs() / 48.0;
        assert!(err_ms < 15.0, "click {err_ms:.1} ms off");
    }

    #[test]
    fn switching_keylock_on_has_no_gap() {
        let p = DeckParams::default();
        let mut d = deck();
        render(&mut d, &p, 1.05, true, 0.5);
        p.keylock.set(true);
        let out = render(&mut d, &p, 1.05, true, 0.2);
        // After the short fade-in the tone is there right away.
        let level = out[480..4_800].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(level > 0.2, "level {level}");
    }
}
