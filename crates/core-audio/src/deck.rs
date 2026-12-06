//! Audio-thread state of one deck: transport, cue logic, hot cues, loops,
//! varispeed playback with optional keylock, and the channel strip DSP.

use std::sync::Arc;

use analysis::grid::BeatGrid;

use crate::color_fx::{ChannelFx, ColorFx};
use crate::dsp::{
    eq_gain_to_knob, hermite, shelf_knob_to_db, EqModel, PitchShifter, ShelfEq, Smoother,
    SweepFilter, ThreeBandEq,
};
use crate::fx::{FxKind, FxState};
use crate::params::{DeckParams, DeckStatus, FxParams};
use crate::track::{StemBuffers, TrackBuffer};
use crate::{HOT_CUES, NUM_FX_UNITS};

/// Frames used to crossfade jumps (hot cues, loops, seeks) to avoid clicks.
const JUMP_FADE: u32 = 96;

/// Time constant (s) with which a scratch follows the platter: short enough
/// to feel direct, long enough to smooth the bursts of jog messages.
const SCRATCH_TAU: f64 = 0.012;
/// Fastest scratch speed (× normal).
const SCRATCH_MAX: f64 = 8.0;
/// Motor torque after letting go of the platter: rate change per second
/// (0 → normal speed in 0.2 s, like a direct-drive turntable).
const SPIN_UP: f64 = 5.0;

/// Spinback: starting speed backwards (× the speed before).
const SPINBACK_SPEED: f64 = 3.0;

/// How the playhead moves apart from normal playback.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Motion {
    /// Normal playback at the tempo (or stopped).
    Normal,
    /// Hand on the platter: the speed follows the jog wheel / mouse.
    Scratch,
    /// Platter let go: the motor brings it back to the normal speed.
    SpinUp,
    /// Brake (turntable switched off) or spinback until standstill.
    Stop {
        /// Output frames done.
        done: f64,
        /// Length in output frames.
        len: f64,
        /// Rate when it started.
        from: f64,
        /// Spinback (quick backwards spin) instead of a brake.
        back: bool,
    },
}

/// Reasons why the slip shadow runs (bits). While any is active, the
/// shadow position plays on at normal speed; when the last one ends, the
/// deck continues there.
pub mod slip {
    /// Scratch (SLIP on).
    pub const SCRATCH: u8 = 1;
    /// Loop (SLIP on).
    pub const LOOP: u8 = 2;
    /// Loop roll (always).
    pub const ROLL: u8 = 4;
    /// Hot cue held (SLIP on).
    pub const HOTCUE: u8 = 8;
    /// Reverse (SLIP on).
    pub const REVERSE: u8 = 16;
    /// Censor (always).
    pub const CENSOR: u8 = 32;
    /// Reasons that only count while SLIP is on.
    pub const OPTIONAL: u8 = SCRATCH | LOOP | HOTCUE | REVERSE;
}

/// The deck as seen by the audio thread.
pub struct Deck {
    /// Loaded track.
    pub track: Option<Arc<TrackBuffer>>,
    /// Separated stems of the loaded track.
    stems: Option<Arc<StemBuffers>>,
    stem_gain: [Smoother; 4],
    /// One sweep filter per stem (vocals, drums, bass, melody).
    stem_filter: [SweepFilter; 4],
    /// Effect units applied to single stems (one state per FX unit).
    stem_fx: Vec<FxState>,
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
    /// Local tempo of the track at the play position (0 = unknown), kept up
    /// to date every block from the beatgrid.
    pub bpm: f64,
    /// Beatgrid of the track (one or more markers; empty = no tempo).
    grid: Arc<BeatGrid>,
    /// Sync lock.
    pub sync: bool,
    /// Order in which decks were started (for choosing the sync master).
    pub started: u64,
    /// Current tempo ratio.
    pub tempo: f64,
    eq: ThreeBandEq,
    /// Shelving EQs of the classic and two-band models (bypassed when flat).
    classic_eq: ShelfEq,
    two_band_eq: ShelfEq,
    /// EQ model chosen in the settings ([`EqModel`] as integer, set by the
    /// engine every block).
    pub eq_model: u32,
    /// One-knob channel effect (mixer "colour" effect).
    color: ColorFx,
    /// Channel effect chosen in the mixer ([`ChannelFx`] as integer, set
    /// by the engine every block).
    pub channel_fx: u32,
    filter: SweepFilter,
    shifter: PitchShifter,
    // High-quality keylock (Signalsmith Stretch) and its block buffers.
    stretch: stretch::Stretch,
    st_in: Vec<f32>,
    st_out: Vec<f32>,
    st_pre: Vec<f32>,
    st_latency: usize,
    st_active: bool,
    /// The simple keylock shifter runs (its latency is read ahead).
    ps_active: bool,
    st_fade: f32,
    /// Smoothed key-shift factor (2^(semitones/12)).
    key_factor: f32,
    /// Fade-in of the direct signal after the stretcher was switched off.
    direct_fade: f32,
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
    /// Transport motion (scratch, spin-up).
    motion: Motion,
    /// Playback rate of the last sample (varispeed motions start from it).
    cur_rate: f64,
    /// Scratch: platter movement (frames) not played yet.
    jog_left: f64,
    /// Scratch: rate at the start and end of this block (linear ramp).
    scratch_ramp: (f64, f64),
    /// Scratch began on a stopped deck (it stays stopped when let go).
    scratch_from_stop: bool,
    /// A stopped deck was let go after a scratch: it does not drift on
    /// while its sound fades out.
    hold_still: bool,
    /// SLIP button state (read from the parameters).
    pub slip_mode: bool,
    /// Why the slip shadow runs ([`slip`] bits, 0 = not running).
    slip_mask: u8,
    /// Slip shadow: where the track would be without the scratch, loop,
    /// reverse … (frames, advances at normal speed).
    slip_pos: f64,
    /// Plays backwards at the tempo (REVERSE).
    reverse: bool,
    /// Plays backwards while held (CENSOR).
    censor: bool,
    /// Loop (in, out, active) before a loop roll replaced it.
    roll_saved: (f64, f64, bool),
    /// Hot cue held in slip mode.
    hotcue_held: Option<usize>,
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
            stem_filter: std::array::from_fn(|_| SweepFilter::new(srf)),
            stem_fx: (0..NUM_FX_UNITS).map(|_| FxState::new(srf)).collect(),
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
            grid: Arc::new(BeatGrid::default()),
            sync: false,
            started: 0,
            tempo: 1.0,
            eq: ThreeBandEq::new(srf),
            classic_eq: ShelfEq::classic(srf),
            two_band_eq: ShelfEq::two_band(srf),
            eq_model: 0,
            color: ColorFx::new(srf),
            channel_fx: 0,
            filter: SweepFilter::new(srf),
            shifter: PitchShifter::new(srf),
            stretch: hq,
            st_in: vec![0.0; 2 * 1024],
            st_out: vec![0.0; 2 * 1024],
            st_pre: vec![0.0; 2 * st_latency.max(1)],
            st_latency,
            st_active: false,
            ps_active: false,
            st_fade: 0.0,
            key_factor: 1.0,
            direct_fade: 1.0,
            stem_peak: [0.0; 4],
            meter_tick: 0,
            gain: Smoother::new(1.0, 10.0, srf),
            run: Smoother::new(0.0, 2.0, srf),
            fade_pos: 0.0,
            fade_left: 0,
            cue_rev: 0,
            last_rate: 1.0,
            motion: Motion::Normal,
            cur_rate: 0.0,
            jog_left: 0.0,
            scratch_ramp: (0.0, 0.0),
            scratch_from_stop: false,
            hold_still: false,
            slip_mode: false,
            slip_mask: 0,
            slip_pos: 0.0,
            reverse: false,
            censor: false,
            roll_saved: (-1.0, -1.0, false),
            hotcue_held: None,
        }
    }

    // ----- slip, reverse, censor, brake, roll --------------------------------

    /// Position that counts for the beat (sync, quantize, tempo): the slip
    /// shadow while it runs, else the play position.
    #[inline]
    pub fn timeline_pos(&self) -> f64 {
        if self.slip_mask != 0 {
            self.slip_pos
        } else {
            self.pos
        }
    }

    /// Slip shadow position in frames, if it runs.
    pub fn slip_position(&self) -> Option<f64> {
        (self.slip_mask != 0).then_some(self.slip_pos)
    }

    /// A reason for the shadow starts (the shadow starts at the play
    /// position if it was not running).
    fn slip_begin(&mut self, cause: u8) {
        if self.slip_mask == 0 {
            self.slip_pos = self.pos;
        }
        self.slip_mask |= cause;
    }

    /// A reason ends; the last one sends the deck to the shadow position.
    fn slip_end(&mut self, cause: u8) {
        if self.slip_mask & cause == 0 {
            return;
        }
        self.slip_mask &= !cause;
        if self.slip_mask == 0 {
            let to = self.slip_pos;
            self.jump(to);
        }
    }

    /// SLIP switched off: the optional reasons end without a jump back.
    fn slip_mode_changed(&mut self, on: bool) {
        self.slip_mode = on;
        if !on {
            self.slip_mask &= !slip::OPTIONAL;
        }
    }

    /// Plays backwards (reverse or censor).
    pub fn backwards(&self) -> bool {
        self.reverse || self.censor
    }

    /// REVERSE on/off: backwards at the tempo (with SLIP: back to the
    /// shadow when switched off).
    pub fn set_reverse(&mut self, on: bool) {
        if self.track.is_none() || on == self.reverse {
            return;
        }
        self.reverse = on;
        if on {
            if self.slip_mode {
                self.slip_begin(slip::REVERSE);
            }
        } else {
            self.slip_end(slip::REVERSE);
        }
    }

    /// CENSOR held/released: backwards, then always back to the shadow.
    pub fn set_censor(&mut self, on: bool) {
        if self.track.is_none() || on == self.censor {
            return;
        }
        self.censor = on;
        if on {
            self.slip_begin(slip::CENSOR);
        } else {
            self.slip_end(slip::CENSOR);
        }
    }

    /// BRAKE (or SPINBACK): slow down to a standstill over `len` output
    /// frames, then stop. Only on a playing deck.
    pub fn brake(&mut self, len: f64, spinback: bool) {
        if !self.playing || self.motion == Motion::Scratch || self.track.is_none() {
            return;
        }
        if matches!(self.motion, Motion::Stop { .. }) {
            return;
        }
        // From the speed it plays at now (tempo, bend, direction).
        let from = if self.cur_rate.abs() > 0.01 {
            self.cur_rate
        } else {
            self.tempo
        };
        self.motion = Motion::Stop {
            done: 0.0,
            len: len.max(16.0),
            from,
            back: spinback,
        };
    }

    /// Loop roll pressed (`on`) or released: a loop of `beats` from the
    /// beat (or fraction) the deck is in; on release the deck continues
    /// where it would have been (always slip).
    pub fn loop_roll(&mut self, beats: f64, on: bool, quantize: bool) {
        if self.track.is_none() {
            return;
        }
        if !on {
            if self.slip_mask & slip::ROLL != 0 {
                let (a, b, act) = self.roll_saved;
                self.loop_in = a;
                self.loop_out = b;
                self.loop_active = act;
                self.slip_end(slip::ROLL);
            }
            return;
        }
        let beats = beats.clamp(1.0 / 32.0, 32.0);
        if self.slip_mask & slip::ROLL == 0 {
            self.roll_saved = (self.loop_in, self.loop_out, self.loop_active);
        }
        self.slip_begin(slip::ROLL);
        let b = self.beat_index_at(self.pos);
        let step = beats.min(1.0);
        let start = if quantize && self.has_grid() {
            (b / step).floor() * step
        } else {
            b
        };
        self.loop_in = self.frame_of_beat(start).max(0.0);
        self.loop_out = self.frame_of_beat(start + beats);
        self.loop_active = self.loop_out > self.loop_in;
        if self.loop_active && self.pos >= self.loop_out {
            let l = self.loop_out - self.loop_in;
            self.pos = self.loop_in + (self.pos - self.loop_in).rem_euclid(l);
        }
    }

    /// A hot cue was released (slip mode: back to the shadow).
    pub fn hot_cue_up(&mut self, index: usize) {
        if self.hotcue_held == Some(index) {
            self.hotcue_held = None;
            self.slip_end(slip::HOTCUE);
        }
    }

    /// Keep the LOOP slip reason in line with the loop state (after a loop
    /// command).
    fn loop_slip(&mut self) {
        let roll = self.slip_mask & slip::ROLL != 0;
        let has = self.slip_mask & slip::LOOP != 0;
        if self.loop_active && !roll && !has && self.slip_mode {
            self.slip_begin(slip::LOOP);
        } else if !self.loop_active && has {
            self.slip_end(slip::LOOP);
        }
    }

    /// Current transport motion.
    pub fn motion(&self) -> Motion {
        self.motion
    }

    /// Is the playhead moving (playing, or scratched on a stopped deck)?
    #[inline]
    pub fn moving(&self) -> bool {
        self.playing || self.motion == Motion::Scratch
    }

    /// Per block: jog touch and platter movement → scratch state.
    fn update_motion(&mut self, params: &DeckParams, normal: f64, n: usize, vinyl: bool) {
        let delta = params.jog_delta.take() * self.sr;
        let touch = params.jog_touch.get() && !vinyl && self.track.is_some();
        let scratching = self.motion == Motion::Scratch;
        if touch && !scratching {
            // Hand on the platter: start from the speed it has now.
            if self.motion == Motion::Normal {
                self.cur_rate = if self.playing { normal } else { 0.0 };
            }
            self.motion = Motion::Scratch;
            self.hold_still = false;
            self.scratch_from_stop = !self.playing;
            self.jog_left = 0.0;
            if self.slip_mode {
                self.slip_begin(slip::SCRATCH);
            }
        } else if !touch && scratching {
            self.release_platter();
        }
        if self.motion == Motion::Scratch {
            self.jog_left += delta;
            // Follow the hand with a short lag (no overshoot): play a share
            // of the remaining movement in this block.
            let g = 1.0 - (-(n as f64) / (SCRATCH_TAU * self.sr)).exp();
            let want = (self.jog_left * g / n.max(1) as f64).clamp(-SCRATCH_MAX, SCRATCH_MAX);
            self.scratch_ramp = (self.cur_rate, want);
        }
    }

    /// Hand off the platter.
    fn release_platter(&mut self) {
        self.jog_left = 0.0;
        let slipped = self.slip_mask & slip::SCRATCH != 0;
        if self.scratch_from_stop && !self.playing {
            // A stopped record stays stopped.
            self.motion = Motion::Normal;
            self.cur_rate = 0.0;
            self.hold_still = true;
        } else if slipped {
            // Slip: playback goes on at the shadow, at full speed.
            self.motion = Motion::Normal;
        } else {
            self.motion = Motion::SpinUp;
        }
        if slipped {
            self.slip_end(slip::SCRATCH);
        }
    }

    /// Playback rate of sample `i` of an `n`-frame block (`normal` = tempo
    /// × bend). Normal playback is exactly `normal` (sync stays exact); the
    /// varispeed motions change the rate per sample, so nothing steps.
    #[inline]
    fn next_rate(&mut self, normal: f64, i: usize, n: usize) -> f64 {
        let dir = if self.backwards() { -1.0 } else { 1.0 };
        let r = match self.motion {
            Motion::Normal if self.hold_still && !self.playing => 0.0,
            Motion::Normal => normal * dir,
            Motion::Scratch => {
                let (a, b) = self.scratch_ramp;
                a + (b - a) * (i + 1) as f64 / n as f64
            }
            Motion::Stop { .. } if !self.playing => {
                // Stopped by pause/cue meanwhile.
                self.motion = Motion::Normal;
                0.0
            }
            Motion::Stop {
                done,
                len,
                from,
                back,
            } => {
                let t = (done / len).min(1.0);
                let r = if back {
                    // Pushed backwards, then slowing down to a stop.
                    -from.abs().max(0.5) * SPINBACK_SPEED * (1.0 - t) * (1.0 - t)
                } else {
                    // Motor off: constant deceleration.
                    from * (1.0 - t)
                };
                if done + 1.0 >= len {
                    self.motion = Motion::Normal;
                    self.playing = false;
                    self.cue_held = false;
                    self.hold_still = true;
                } else {
                    self.motion = Motion::Stop {
                        done: done + 1.0,
                        len,
                        from,
                        back,
                    };
                }
                r
            }
            Motion::SpinUp => {
                let target = if self.playing { normal * dir } else { 0.0 };
                let step = SPIN_UP / self.sr;
                let r = if self.cur_rate < target {
                    (self.cur_rate + step).min(target)
                } else {
                    (self.cur_rate - step).max(target)
                };
                if r == target {
                    self.motion = Motion::Normal;
                }
                r
            }
        };
        self.cur_rate = r;
        r
    }

    fn frames(&self) -> f64 {
        self.track
            .as_ref()
            .map(|t| t.frames() as f64)
            .unwrap_or(0.0)
    }

    /// Is a beatgrid known (track loaded with a tempo)?
    #[inline]
    pub fn has_grid(&self) -> bool {
        self.track.is_some() && !self.grid.is_empty()
    }

    /// Is the tempo of the track variable (several grid markers)?
    pub fn grid_variable(&self) -> bool {
        self.grid.is_variable()
    }

    /// Update the local tempo at the play position (every block).
    #[inline]
    pub fn refresh_bpm(&mut self) {
        self.bpm = if self.has_grid() {
            self.grid.bpm_at(self.timeline_pos() / self.sr)
        } else {
            0.0
        };
    }

    /// Length of the beat at the play position in frames (120 BPM if
    /// unknown).
    pub fn beat_len(&self) -> f64 {
        if self.has_grid() {
            self.grid.beat_len_at(self.timeline_pos() / self.sr) * self.sr
        } else {
            0.5 * self.sr
        }
    }

    /// Fractional beat index at a position in frames (0 = a downbeat).
    #[inline]
    pub fn beat_index_at(&self, pos: f64) -> f64 {
        if self.has_grid() {
            self.grid.beat_at(pos / self.sr)
        } else {
            pos / (0.5 * self.sr)
        }
    }

    /// Frame position of a (fractional) beat index.
    #[inline]
    pub fn frame_of_beat(&self, beat: f64) -> f64 {
        if self.has_grid() {
            self.grid.time_at(beat) * self.sr
        } else {
            beat * 0.5 * self.sr
        }
    }

    /// Beat phase 0..1 at a position.
    pub fn beat_phase_at(&self, pos: f64) -> f64 {
        self.beat_index_at(pos).rem_euclid(1.0)
    }

    /// Fractional beat index on the timeline (0 = first downbeat): at the
    /// slip shadow while it runs, else at the play position.
    pub fn beat_index(&self) -> f64 {
        self.beat_index_at(self.timeline_pos())
    }

    /// Current beat phase (on the timeline).
    pub fn beat_phase(&self) -> f64 {
        self.beat_phase_at(self.timeline_pos())
    }

    /// Nearest beat to a position.
    pub fn nearest_beat(&self, pos: f64) -> f64 {
        self.frame_of_beat(self.beat_index_at(pos).round())
    }

    /// Effective BPM (track BPM × tempo).
    pub fn effective_bpm(&self) -> f64 {
        self.bpm * self.tempo
    }

    /// Take over the playback state of `src` (sandbox copy): same track,
    /// stems, grid, position and loop. The DSP state starts fresh. Returns
    /// what this deck held before, to be freed elsewhere.
    pub fn mirror_from(
        &mut self,
        src: &Deck,
    ) -> (
        Option<Arc<TrackBuffer>>,
        Option<Arc<StemBuffers>>,
        Arc<BeatGrid>,
    ) {
        let old_track = std::mem::replace(&mut self.track, src.track.clone());
        let old_stems = std::mem::replace(&mut self.stems, src.stems.clone());
        let old_grid = std::mem::replace(&mut self.grid, src.grid.clone());
        self.pos = src.pos;
        self.playing = src.playing;
        self.cue_point = src.cue_point;
        self.cue_held = false;
        self.cue_latched = src.cue_latched;
        self.hot_cues = src.hot_cues;
        self.loop_in = src.loop_in;
        self.loop_out = src.loop_out;
        self.loop_active = src.loop_active;
        self.bpm = src.bpm;
        self.sync = src.sync;
        self.started = src.started;
        self.tempo = src.tempo;
        self.stem_gain = src.stem_gain;
        self.gain = src.gain;
        self.run = src.run;
        self.fade_left = 0;
        self.cue_rev = src.cue_rev;
        self.last_rate = src.last_rate;
        self.shifter.reset();
        self.ps_active = false;
        self.st_active = false;
        self.st_fade = 0.0;
        self.key_factor = src.key_factor;
        self.direct_fade = 1.0;
        self.stem_peak = [0.0; 4];
        self.reset_motion();
        self.reverse = src.reverse;
        (old_track, old_stems, old_grid)
    }

    /// Give up the track, stems and grid (the sandbox ended).
    pub fn release(
        &mut self,
        empty: Arc<BeatGrid>,
    ) -> (
        Option<Arc<TrackBuffer>>,
        Option<Arc<StemBuffers>>,
        Arc<BeatGrid>,
    ) {
        self.playing = false;
        let t = self.track.take();
        let s = self.stems.take();
        (t, s, std::mem::replace(&mut self.grid, empty))
    }

    /// Set the main cue and all hot cues (seconds), e.g. cues taken over
    /// from the sandbox.
    pub fn set_cues(&mut self, cue_point: f64, hot_cues: [Option<f64>; HOT_CUES]) {
        self.cue_point = cue_point * self.sr;
        for (h, c) in self.hot_cues.iter_mut().zip(hot_cues) {
            *h = c.map(|s| s * self.sr).unwrap_or(-1.0);
        }
        self.bump_cues();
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
        if quantize && self.playing && self.has_grid() {
            let mut d = self.beat_phase() - self.beat_phase_at(to);
            if d > 0.5 {
                d -= 1.0;
            } else if d < -0.5 {
                d += 1.0;
            }
            let target = self.frame_of_beat(self.beat_index_at(to) + d);
            self.jump(target);
        } else {
            self.jump(to);
        }
    }

    fn snap(&self, pos: f64, quantize: bool) -> f64 {
        if quantize && self.has_grid() {
            self.nearest_beat(pos).max(0.0)
        } else {
            pos
        }
    }

    // ----- commands ---------------------------------------------------------

    /// Load a track. Returns the replaced track and grid (to be freed off
    /// the audio thread).
    pub fn load(
        &mut self,
        track: Arc<TrackBuffer>,
        grid: Arc<BeatGrid>,
        cue_point: f64,
        hot_cues: [Option<f64>; HOT_CUES],
        start_at: f64,
        play: bool,
    ) -> (Option<Arc<TrackBuffer>>, Arc<BeatGrid>) {
        let old = self.track.replace(track);
        let old_grid = std::mem::replace(&mut self.grid, grid);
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
        self.ps_active = false;
        self.reset_motion();
        self.bump_cues();
        self.refresh_bpm();
        (old, old_grid)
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
        self.reset_motion();
        self.track.take()
    }

    /// Back to plain playback (new track, eject).
    fn reset_motion(&mut self) {
        self.motion = Motion::Normal;
        self.cur_rate = 0.0;
        self.jog_left = 0.0;
        self.hold_still = false;
        self.slip_mask = 0;
        self.reverse = false;
        self.censor = false;
        self.hotcue_held = None;
    }

    /// Update the beatgrid.
    /// Ignored (returns `false`) if another track is loaded. Running loops keep
    /// their length in frames; only new loops use the new grid.
    /// `Ok(old grid)` when applied, `Err(new grid)` when not – either way the
    /// returned grid is freed off the audio thread.
    pub fn set_beatgrid(
        &mut self,
        track_id: u64,
        grid: Arc<BeatGrid>,
    ) -> Result<Arc<BeatGrid>, Arc<BeatGrid>> {
        if self.track.as_ref().is_some_and(|t| t.id == track_id) {
            let old = std::mem::replace(&mut self.grid, grid);
            self.refresh_bpm();
            Ok(old)
        } else {
            Err(grid)
        }
    }

    /// Start playback.
    pub fn play(&mut self) {
        self.hold_still = false;
        if matches!(self.motion, Motion::Stop { .. }) {
            // Play during a brake: the motor takes over again.
            self.motion = Motion::SpinUp;
        }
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
            if self.slip_mode && self.hotcue_held.is_none() {
                // Slip: the cue plays while held, then back to the shadow.
                self.slip_begin(slip::HOTCUE);
                self.hotcue_held = Some(index);
            }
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
        // Loop length in beats of the grid (follows tempo changes).
        let len_from = |d: &Self, start: f64| {
            if d.has_grid() {
                d.frame_of_beat(d.beat_index_at(start) + beats) - start
            } else {
                beats * d.beat_len()
            }
        };
        if self.loop_active
            && ((self.loop_out - self.loop_in) - len_from(self, self.loop_in)).abs() < 1.0
        {
            self.loop_active = false;
            self.loop_slip();
            return;
        }
        let start = if quantize && self.has_grid() {
            // Start on the beat we are in.
            self.frame_of_beat(self.beat_index_at(self.pos).floor())
        } else {
            self.pos
        };
        self.loop_in = start.max(0.0);
        self.loop_out = self.loop_in + len_from(self, self.loop_in);
        self.loop_active = true;
        self.loop_slip();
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
                self.loop_slip();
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
            self.loop_slip();
        } else if self.loop_in >= 0.0 && self.loop_out > self.loop_in {
            self.loop_active = true;
            self.loop_slip();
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
        // In beats of the grid: the phase stays, also across tempo changes.
        let by_beats = |d: &Self, pos: f64| d.frame_of_beat(d.beat_index_at(pos) + beats);
        if self.loop_active {
            let (a, b) = (by_beats(self, self.loop_in), by_beats(self, self.loop_out));
            self.loop_in = a;
            self.loop_out = b;
        }
        let to = by_beats(self, self.pos);
        self.jump(to);
    }

    /// Align the beat phase with a leader phase.
    pub fn align_phase(&mut self, leader_phase: f64) {
        if !self.has_grid() {
            return;
        }
        let mut d = leader_phase - self.beat_phase();
        if d > 0.5 {
            d -= 1.0;
        } else if d < -0.5 {
            d += 1.0;
        }
        let to = self.frame_of_beat(self.beat_index() + d);
        if self.slip_mask != 0 {
            // Slipping: the shadow is what plays in time.
            self.slip_pos = to;
        } else {
            self.jump(to);
        }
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

    /// Read the four stems of a frame (vocals, drums, bass, melody). Melody
    /// is the residual `original − vocals − drums − bass`, so the four always
    /// add up to the original.
    #[inline]
    fn read_stems(&self, track: &TrackBuffer, st: &StemBuffers, pos: f64) -> [[f32; 2]; 4] {
        let o = self.read(track, pos);
        let v = Self::read_stem(&st.vocals, pos);
        let d = Self::read_stem(&st.drums, pos);
        let b = Self::read_stem(&st.bass, pos);
        let m = [o[0] - v[0] - d[0] - b[0], o[1] - v[1] - d[1] - b[1]];
        [v, d, b, m]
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
        fx: &[FxParams],
        deck_index: usize,
    ) {
        self.last_rate = rate;
        self.stem_peak = [0.0; 4];
        // Empty deck: nothing to do (no reading, stretching or strip DSP).
        if self.track.is_none() {
            out.iter_mut().for_each(|f| *f = [0.0; 2]);
            self.st_active = false;
            self.ps_active = false;
            return;
        }
        let n_block = out.len();
        // Beat at the block start and beats per frame (beat-synced channel
        // effects).
        let beat0 = self.beat_index();
        let beat_step = rate / self.beat_len().max(1.0);
        self.slip_mode_changed(params.slip.get());
        self.update_motion(params, rate, n_block, params.vinyl_on());
        // Scratching, spinning up, braking, backwards: the pitch follows the
        // speed like on vinyl (no keylock, no key shift until normal again).
        let varispeed = self.motion != Motion::Normal || self.backwards();
        // High-quality keylock (Signalsmith Stretch) works on blocks and has
        // a latency. To stay on the beat, the track is read ahead by that
        // latency (× rate), so the stretched output lines up with `pos`.
        let keylock_on = params.keylock.get() && rate > 0.5 && !varispeed;
        // Key shift: smoothed per block (≈ 20 ms) so changes don't click.
        let shift_target = 2f32.powf(params.key_shift.get().clamp(-12.0, 12.0) / 12.0);
        let k = 1.0 - (-(out.len() as f32) / (0.02 * self.sr as f32)).exp();
        self.key_factor += (shift_target - self.key_factor) * k;
        if (self.key_factor - shift_target).abs() < 1e-5 {
            self.key_factor = shift_target;
        }
        let shifting = (self.key_factor - 1.0).abs() > 1e-5;
        // Transposition: keylock undoes the speed change, key shift adds on top.
        let transpose = if keylock_on { (1.0 / rate) as f32 } else { 1.0 } * self.key_factor;
        // No key shift while scratching / playing slowly or backwards.
        let pitch_on = keylock_on || (shifting && rate > 0.5 && !varispeed);
        let use_hq = hq_keylock && pitch_on && out.len() * 2 <= self.st_in.len();
        // Simple keylock: runs whenever keylock/key shift is on (also at
        // ratio 1, so its constant latency never switches on and off).
        let simple = pitch_on && !use_hq && rate > 0.5;
        let ahead = if use_hq {
            self.st_latency as f64 * rate
        } else if simple {
            self.shifter.latency() as f64 * rate
        } else {
            0.0
        };
        if simple && !self.ps_active {
            // Pre-roll with the audio just before the read position, so the
            // shifter has sound at once and stays on the beat.
            self.shifter.reset();
            if let Some(t) = self.track.as_deref() {
                let n = (self.shifter.latency() * 2.0) as usize + 4;
                let start = self.pos + ahead - n as f64 * rate;
                for i in 0..n {
                    let fr = self.read(t, start + i as f64 * rate);
                    self.shifter.push(fr);
                }
            }
        }
        if !simple && self.ps_active {
            self.direct_fade = 0.0;
        }
        self.ps_active = simple;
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
                self.stretch.set_transpose(transpose);
                self.stretch.seek(&mut self.st_pre, rate);
            }
            self.st_fade = 0.0;
        }
        if !use_hq && self.st_active {
            // Leaving the stretcher: fade the direct signal in (its output
            // and the direct read are not sample-aligned).
            self.direct_fade = 0.0;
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
        let stems = self.stems.clone();
        let stem_targets: [f32; 4] = std::array::from_fn(|i| params.stems[i].get());
        let filter_targets: [f32; 4] = std::array::from_fn(|i| params.stem_filter[i].get());
        // Effect units routed to single stems of this deck.
        let fx_route: [StemFxRoute; NUM_FX_UNITS] = std::array::from_fn(|u| {
            fx.get(u)
                .map(|p| StemFxRoute::read(p, deck_index))
                .unwrap_or_default()
        });
        let beat_sec = {
            let bpm = self.effective_bpm();
            if bpm > 1.0 {
                (60.0 / bpm) as f32
            } else {
                0.5
            }
        };
        let filters_active =
            (0..4).any(|k| filter_targets[k].abs() > 1e-6 || !self.stem_filter[k].is_idle());
        let fx_active = fx_route
            .iter()
            .zip(&self.stem_fx)
            .any(|(r, s)| !s.idle(r.enabled && r.mask != 0));
        let stem_busy = filters_active || fx_active;
        let mut moved = 0.0;
        let normal = rate;
        for (i, f) in out.iter_mut().enumerate() {
            let rate = self.next_rate(normal, i, n_block);
            // Slip shadow: plays on at normal speed (in the local tempo).
            if self.slip_mask != 0 && self.playing {
                self.slip_pos = (self.slip_pos + normal).min(frames);
            }
            let run = self.run.next(if self.moving() { 1.0 } else { 0.0 });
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
            // The stem path is only used while something acts on single
            // stems; otherwise the original is played untouched.
            let st = stems
                .as_deref()
                .filter(|_| stem_busy || g.iter().any(|x| (x - 1.0).abs() > 1e-4));
            let mut s = [0.0f32; 2];
            let mut parts = [[0.0f32; 2]; 4];
            if run > 0.0001 {
                let p = self.ahead_pos(self.pos, ahead);
                match st {
                    Some(sb) => {
                        parts = self.read_stems(&track, sb, p);
                        if self.fade_left > 0 {
                            let t = self.fade_left as f32 / JUMP_FADE as f32;
                            let fp = self.ahead_pos(self.fade_pos, ahead);
                            let o = self.read_stems(&track, sb, fp);
                            for (a, b) in parts.iter_mut().zip(o) {
                                a[0] = a[0] * (1.0 - t) + b[0] * t;
                                a[1] = a[1] * (1.0 - t) + b[1] * t;
                            }
                        }
                        // Filter each stem (melody = residual, filtered after
                        // it was computed), then volume and run ramp.
                        for (k, x) in parts.iter_mut().enumerate() {
                            self.stem_filter[k].process(x, filter_targets[k]);
                            let w = g[k] * run;
                            x[0] *= w;
                            x[1] *= w;
                        }
                    }
                    None => {
                        s = self.read(&track, p);
                        if self.fade_left > 0 {
                            let t = self.fade_left as f32 / JUMP_FADE as f32;
                            let fp = self.ahead_pos(self.fade_pos, ahead);
                            let o = self.read(&track, fp);
                            s[0] = s[0] * (1.0 - t) + o[0] * t;
                            s[1] = s[1] * (1.0 - t) + o[1] * t;
                        }
                        s[0] *= run;
                        s[1] *= run;
                    }
                }
                if self.fade_left > 0 {
                    self.fade_pos += rate;
                    self.fade_left -= 1;
                }
                let before = self.pos;
                self.pos += rate;
                moved += rate;
                if self.loop_active && self.loop_out > self.loop_in {
                    let len = self.loop_out - self.loop_in;
                    if self.pos >= self.loop_out {
                        // Seamless wrap: no fade needed inside a loop.
                        self.pos -= len * ((self.pos - self.loop_in) / len).floor();
                    } else if rate < 0.0 && self.pos < self.loop_in && before >= self.loop_in {
                        // Backwards (scratch, reverse) wraps to the loop end.
                        self.pos += len * ((self.loop_in - self.pos) / len).ceil();
                    }
                }
                if self.pos >= frames {
                    self.pos = frames;
                    if self.motion == Motion::Scratch {
                        self.jog_left = self.jog_left.min(0.0);
                    } else {
                        self.playing = false;
                        self.cue_held = false;
                    }
                }
                if self.pos < 0.0 {
                    self.pos = 0.0;
                    self.jog_left = self.jog_left.max(0.0);
                }
            }
            if st.is_some() {
                // Stems routed to an effect unit are summed per unit and go
                // through the effect before the final mix. Their volume is
                // applied before the effect, so an echo rings out after the
                // stem is muted. A stem goes through the first unit it is
                // assigned to.
                let mut used = [false; 4];
                for (u, fx) in self.stem_fx.iter_mut().enumerate() {
                    let r = &fx_route[u];
                    if fx.idle(r.enabled && r.mask != 0) {
                        continue;
                    }
                    let mut x = [0.0f32; 2];
                    for k in 0..4 {
                        if r.mask & (1 << k) != 0 && !used[k] {
                            used[k] = true;
                            x[0] += parts[k][0];
                            x[1] += parts[k][1];
                        }
                    }
                    fx.process(
                        &mut x,
                        r.kind,
                        r.enabled && r.mask != 0,
                        r.wet,
                        r.param,
                        r.beats,
                        beat_sec,
                    );
                    s[0] += x[0];
                    s[1] += x[1];
                }
                for k in 0..4 {
                    if !used[k] {
                        s[0] += parts[k][0];
                        s[1] += parts[k][1];
                    }
                }
            }
            // Simple keylock (fallback): per-sample delay-line shifter.
            // No keylock while scratching / playing backwards.
            if simple {
                self.shifter.process(&mut s, transpose);
            }
            if self.direct_fade < 1.0 {
                self.direct_fade = (self.direct_fade + 1.0 / 256.0).min(1.0);
                s[0] *= self.direct_fade;
                s[1] *= self.direct_fade;
            }
            *f = s;
        }
        if self.motion == Motion::Scratch {
            self.jog_left -= moved;
        }
        self.last_rate = self.cur_rate;
        // High-quality keylock: transpose the whole block by 1/rate.
        if use_hq {
            let n = out.len();
            for (i, f) in out.iter().enumerate() {
                self.st_in[2 * i] = f[0];
                self.st_in[2 * i + 1] = f[1];
            }
            self.stretch.set_transpose(transpose);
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

        self.strip(out, params, beat_sec, beat0, beat_step);
    }

    /// Channel strip after the source: trim, EQ, filter and channel effect.
    pub(crate) fn strip(
        &mut self,
        out: &mut [[f32; 2]],
        params: &DeckParams,
        beat_sec: f32,
        beat0: f64,
        beat_step: f64,
    ) {
        let gain_target = params.gain.get();
        let kills = [
            params.kill[0].get(),
            params.kill[1].get(),
            params.kill[2].get(),
        ];
        // Band gains of the knobs (Automix multiplies in).
        let band: [f32; 3] = std::array::from_fn(|b| params.eq[b].get() * params.auto_eq[b].get());
        // EQ model: the isolator works on the gains directly; the shelving
        // models turn the knob positions into dB and leave the isolator to
        // the kill switches (a kill is a real kill in every model).
        let model = EqModel::from_u32(self.eq_model);
        let kill_gain = |b: usize| if kills[b] { 0.0 } else { 1.0 };
        let shelf_db = |b: usize| shelf_knob_to_db(eq_gain_to_knob(band[b]));
        let (eq_targets, classic_db, two_db) = match model {
            EqModel::Isolator => (
                std::array::from_fn(|b| if kills[b] { 0.0 } else { band[b] }),
                [0.0; 3],
                [0.0; 3],
            ),
            EqModel::Classic => (
                std::array::from_fn(kill_gain),
                std::array::from_fn(shelf_db),
                [0.0; 3],
            ),
            EqModel::TwoBand => (
                std::array::from_fn(kill_gain),
                [0.0; 3],
                [shelf_db(0), 0.0, shelf_db(2)],
            ),
        };
        // Automix may add a high-pass on top of the user's filter.
        // The channel knob drives the chosen channel effect; with "Filter"
        // it is the sweep filter. Automix's high-pass always goes to the
        // filter.
        let cfx = ChannelFx::from_u32(self.channel_fx);
        let knob = params.filter.get();
        let auto_hpf = params.auto_hpf.get();
        let (filter, color_knob) = if cfx == ChannelFx::Filter {
            ((knob + auto_hpf).clamp(-1.0, 1.0), 0.0)
        } else {
            (auto_hpf.clamp(-1.0, 1.0), knob)
        };
        for f in out.iter_mut() {
            let mut s = *f;
            let g = self.gain.next(gain_target);
            s[0] *= g;
            s[1] *= g;
            self.classic_eq.process(&mut s, classic_db);
            self.two_band_eq.process(&mut s, two_db);
            self.eq.process(&mut s, eq_targets);
            self.filter.process(&mut s, filter);
            *f = s;
        }
        // Channel effect (bypassed – bit-identical – when off and silent).
        self.color
            .process(out, cfx, color_knob, beat_sec, beat0, beat_step);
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
        let speed = if self.moving() { self.last_rate } else { 0.0 };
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
        st.slip_position
            .set(self.slip_position().map(|p| p / sr).unwrap_or(-1.0));
        st.reverse.set(self.backwards());
        st.censor.set(self.censor);
        st.braking.set(matches!(self.motion, Motion::Stop { .. }));
        st.scratching.set(self.motion == Motion::Scratch);
        st.beat_phase.set(if self.bpm > 0.0 {
            self.beat_phase() as f32
        } else {
            0.0
        });
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    pub(crate) use super::tests::deck_with_stems as deck_with_stems_for_bench;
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
            Arc::new(analysis::grid::BeatGrid::constant(bpm, 0.0)),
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
        d.render(&mut buf, &p, 1.0, true, &[], 0);
    }

    // ----- stems: volume, filter, effects -----------------------------------

    const SR: u32 = 48_000;

    fn sine(f: f32, i: usize) -> f32 {
        (std::f32::consts::TAU * f * i as f32 / SR as f32).sin()
    }

    /// A deck with a track made of three stems (+ a residual "melody") and
    /// the stems attached. Returns the deck.
    pub(crate) fn deck_with_stems(secs: f64) -> Deck {
        let n = (secs * SR as f64) as usize;
        let q = |x: f32| (x * 32_767.0).round() as i16;
        let mut v = Vec::with_capacity(2 * n);
        let mut dr = Vec::with_capacity(2 * n);
        let mut b = Vec::with_capacity(2 * n);
        let mut mix = Vec::with_capacity(2 * n);
        for i in 0..n {
            let (sv, sd, sb, sm) = (
                0.2 * sine(5_000.0, i),
                0.2 * sine(1_200.0, i),
                0.2 * sine(80.0, i),
                0.1 * sine(440.0, i),
            );
            for _ in 0..2 {
                v.push(q(sv));
                dr.push(q(sd));
                b.push(q(sb));
                // The original is exactly the (quantised) stems + melody.
                mix.push(
                    q(sv) as f32 / 32_768.0
                        + q(sd) as f32 / 32_768.0
                        + q(sb) as f32 / 32_768.0
                        + sm,
                );
            }
        }
        let mut d = Deck::new(SR);
        d.load(
            Arc::new(TrackBuffer::new(9, mix, SR)),
            Arc::new(analysis::grid::BeatGrid::constant(120.0, 0.0)),
            0.0,
            [None; HOT_CUES],
            0.0,
            true,
        );
        let none = d.set_stems(Arc::new(StemBuffers {
            track_id: 9,
            vocals: v,
            drums: dr,
            bass: b,
        }));
        assert!(none.is_none());
        d
    }

    fn render_with(d: &mut Deck, p: &DeckParams, fx: &[FxParams], frames: usize) -> Vec<[f32; 2]> {
        let mut out = vec![[0.0f32; 2]; frames];
        for chunk in out.chunks_mut(512) {
            d.render(chunk, p, 1.0, false, fx, 0);
        }
        out
    }

    fn rms(x: &[[f32; 2]]) -> f32 {
        (x.iter().map(|f| f[0] * f[0]).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn stem_filter_centre_is_transparent_and_lowpass_cuts() {
        let mut f = SweepFilter::new(SR as f32);
        for i in 0..20_000 {
            let x = 0.3 * sine(5_000.0, i) + 0.2 * sine(97.0, i);
            let mut fr = [x, -x];
            f.process(&mut fr, 0.0);
            assert!((fr[0] - x).abs() <= 1e-6 && (fr[1] + x).abs() <= 1e-6);
        }
        assert!(f.is_idle());
        // Low-pass at −0.8 (≈ 190 Hz) on a 5 kHz sine: at least −30 dB.
        let mut f = SweepFilter::new(SR as f32);
        let mut out = Vec::new();
        for i in 0..48_000 {
            let mut fr = [sine(5_000.0, i); 2];
            f.process(&mut fr, -0.8);
            if i > 12_000 {
                out.push(fr);
            }
        }
        let r = rms(&out);
        assert!(r < 0.707 * 0.032, "5 kHz only reduced to rms {r}");
    }

    #[test]
    fn stem_filter_survives_fast_sweeps() {
        let mut f = SweepFilter::new(SR as f32);
        let mut seed = 12_345u32;
        for i in 0..200_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            // Jump the knob to a random position every 7 samples.
            let t = if i % 7 == 0 {
                (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
            } else {
                0.9
            };
            let mut fr = [sine(3_000.0, i) * 0.9, sine(60.0, i)];
            f.process(&mut fr, t);
            assert!(fr[0].is_finite() && fr[1].is_finite(), "NaN at {i}");
        }
    }

    #[test]
    fn stems_sum_to_the_original() {
        let d = deck_with_stems(0.5);
        let t = d.track.clone().unwrap();
        let sb = d.stems.clone().unwrap();
        for i in 0..20_000 {
            let pos = i as f64 * 1.013;
            let parts = d.read_stems(&t, &sb, pos);
            let o = d.read(&t, pos);
            for ch in 0..2 {
                let s: f32 = parts.iter().map(|p| p[ch]).sum();
                assert!((s - o[ch]).abs() < 1e-5, "{s} vs {}", o[ch]);
            }
        }
    }

    #[test]
    fn untouched_stems_play_the_original() {
        // Same track with and without stems: identical output when all stem
        // volumes are 100 % and all stem filters are off.
        let mut with = deck_with_stems(1.0);
        let mut without = deck_with_stems(1.0);
        let _ = without.take_stems();
        let p = DeckParams::default();
        let a = render_with(&mut with, &p, &[], 24_000);
        let b = render_with(&mut without, &p, &[], 24_000);
        assert_eq!(a, b);
    }

    #[test]
    fn stem_volume_and_filter_act_on_one_stem() {
        let p = DeckParams::default();
        let mut d = deck_with_stems(2.0);
        let full = rms(&render_with(&mut d, &p, &[], 24_000)[4_000..]);
        // Vocals (5 kHz) muted → level drops.
        let mut d = deck_with_stems(2.0);
        p.stems[0].set(0.0);
        let muted = rms(&render_with(&mut d, &p, &[], 24_000)[4_000..]);
        p.stems[0].set(1.0);
        assert!(muted < full * 0.9, "{muted} vs {full}");
        // Low-pass only on the vocals removes the same energy.
        let mut d = deck_with_stems(2.0);
        p.stem_filter[0].set(-0.9);
        let filtered = rms(&render_with(&mut d, &p, &[], 48_000)[24_000..]);
        assert!((filtered - muted).abs() < 0.02, "{filtered} vs {muted}");
        // Filter back to the centre: the deck returns to the original path.
        p.stem_filter[0].set(0.0);
        let _ = render_with(&mut d, &p, &[], 48_000);
        assert!(d.stem_filter[0].is_idle());
    }

    #[test]
    fn echo_on_a_stem_rings_out_after_muting() {
        let p = DeckParams::default();
        let fx: Vec<FxParams> = (0..NUM_FX_UNITS).map(FxParams::new).collect();
        // Echo (kind 1) on deck A, vocals only.
        fx[0].kind.set(1);
        fx[0].enabled.set(true);
        fx[0].assign.set(1);
        fx[0].stem_mask.set(0b0001);
        fx[0].wet.set(0.6);
        fx[0].param.set(0.6);
        let mut d = deck_with_stems(3.0);
        // Only the vocals play.
        for s in &p.stems[1..] {
            s.set(0.0);
        }
        let _ = render_with(&mut d, &p, &fx, 48_000);
        // Mute the vocals: the echo keeps sounding for a while.
        p.stems[0].set(0.0);
        let tail = render_with(&mut d, &p, &fx, 24_000);
        let early = rms(&tail[2_000..6_000]);
        assert!(early > 0.005, "echo stopped abruptly: rms {early}");
        assert!(tail.iter().all(|f| f[0].is_finite() && f[1].is_finite()));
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

    /// Render `blocks` blocks of `n` frames at normal rate 1, moving the
    /// platter by `per_block` seconds each block while touched. Returns
    /// (positions after each sample, rate of each sample, output).
    fn scratch_run(
        d: &mut Deck,
        p: &DeckParams,
        blocks: usize,
        n: usize,
        per_block: f64,
    ) -> (Vec<f64>, Vec<f64>, Vec<f32>) {
        let mut pos = Vec::new();
        let mut rates = Vec::new();
        let mut out = Vec::new();
        let mut buf = vec![[0.0f32; 2]; 1];
        for _ in 0..blocks {
            if p.jog_touch.get() {
                p.jog_delta.add(per_block);
            }
            // One frame per render call would bypass the block ramp, so render
            // the block in one go and sample the trajectory from it.
            buf.resize(n, [0.0; 2]);
            let before = d.pos;
            d.render(&mut buf, p, 1.0, false, &[], 0);
            pos.push(d.pos);
            rates.push((d.pos - before) / n as f64);
            out.extend(buf.iter().map(|f| f[0]));
        }
        (pos, rates, out)
    }

    #[test]
    fn jog_touch_scratches_at_the_platter_speed_and_spins_back_up() {
        let mut d = deck_with_track(20.0, 120.0);
        d.pos = 5.0 * 48_000.0;
        d.play();
        let p = DeckParams::default();
        let n = 256;
        let (_, _, _) = scratch_run(&mut d, &p, 20, n, 0.0);
        // Touch: the hand holds the platter → the record stops.
        p.jog_touch.set(true);
        let (_, rates, _) = scratch_run(&mut d, &p, 20, n, 0.0);
        assert!(
            rates.last().unwrap().abs() < 0.01,
            "held: {:?}",
            rates.last()
        );
        assert_eq!(d.motion(), Motion::Scratch);
        // Backwards at half speed (−0.5 × 256 frames per block).
        let per = -0.5 * n as f64 / 48_000.0;
        let start = d.pos;
        let (_, rates, _) = scratch_run(&mut d, &p, 60, n, per);
        let r = *rates.last().unwrap();
        assert!((r + 0.5).abs() < 0.02, "backwards rate {r}");
        // The deck played exactly the platter movement (minus the lag).
        let played = d.pos - start;
        let want = per * 60.0 * 48_000.0;
        assert!(
            (played - want).abs() < 0.03 * 48_000.0,
            "{played} vs {want}"
        );
        // Let go: back to the normal speed without a jump.
        p.jog_touch.set(false);
        let mut last = d.cur_rate;
        let mut max_step = 0.0f64;
        let mut buf = vec![[0.0f32; 2]; 1];
        for _ in 0..(48_000 / 2) {
            d.render(&mut buf, &p, 1.0, false, &[], 0);
            max_step = max_step.max((d.cur_rate - last).abs());
            last = d.cur_rate;
        }
        assert_eq!(d.motion(), Motion::Normal);
        assert!((d.cur_rate - 1.0).abs() < 1e-12);
        assert!(
            max_step <= SPIN_UP / 48_000.0 + 1e-9,
            "rate step {max_step}"
        );
        assert!(d.playing);
    }

    #[test]
    fn scratching_a_stopped_deck_plays_and_stays_stopped_after() {
        let mut d = deck_with_track(10.0, 120.0);
        d.pos = 48_000.0;
        let p = DeckParams::default();
        p.jog_touch.set(true);
        let (_, _, out) = scratch_run(&mut d, &p, 40, 256, 0.004);
        assert!(d.pos > 48_000.0 + 0.1 * 48_000.0, "moved {}", d.pos);
        assert!(
            out.iter().any(|v| v.abs() > 0.1),
            "audible while scratching"
        );
        p.jog_touch.set(false);
        let at = d.pos;
        let (_, _, _) = scratch_run(&mut d, &p, 20, 256, 0.0);
        assert!(!d.playing && (d.pos - at).abs() < 1.0);
    }

    #[test]
    fn slow_and_backward_scratches_do_not_click() {
        // A 220 Hz sine changes by at most 0.0144 per sample at rate 1; back
        // and forth around 0 the steps must stay below that (no clicks).
        let sr = 48_000;
        let n = sr as usize * 6;
        let s: Vec<f32> = (0..n * 2)
            .map(|i| (std::f32::consts::TAU * 220.0 * (i / 2) as f32 / sr as f32).sin() * 0.5)
            .collect();
        let mut d = Deck::new(sr);
        d.load(
            Arc::new(TrackBuffer::new(3, s, sr)),
            Arc::new(analysis::grid::BeatGrid::constant(120.0, 0.0)),
            0.0,
            [None; HOT_CUES],
            3.0,
            true,
        );
        let p = DeckParams::default();
        let mut out = Vec::new();
        for k in 0..400 {
            p.jog_touch.set(true);
            // Slow sine-shaped back-and-forth movement (±0.8 × speed).
            let v = 0.8 * (k as f64 * 0.05).sin();
            p.jog_delta.add(v * 256.0 / sr as f64);
            let mut buf = vec![[0.0f32; 2]; 256];
            d.render(&mut buf, &p, 1.0, false, &[], 0);
            out.extend(buf.iter().map(|f| f[0]));
        }
        let max_step = out
            .windows(2)
            .skip(512)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(max_step < 0.0144, "jump of {max_step}");
        assert!(out.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn keylock_is_off_while_scratching_and_back_afterwards() {
        let mut d = deck_with_track(10.0, 120.0);
        d.play();
        let p = DeckParams::default();
        p.keylock.set(true);
        let mut buf = vec![[0.0f32; 2]; 256];
        d.render(&mut buf, &p, 1.05, false, &[], 0);
        assert!(d.ps_active, "keylock running");
        p.jog_touch.set(true);
        d.render(&mut buf, &p, 1.05, false, &[], 0);
        assert!(!d.ps_active, "no keylock while scratching");
        p.jog_touch.set(false);
        for _ in 0..100 {
            d.render(&mut buf, &p, 1.05, false, &[], 0);
        }
        assert_eq!(d.motion(), Motion::Normal);
        assert!(d.ps_active, "keylock back after the spin-up");
    }

    /// A deck with a 220 Hz sine (smooth, so any discontinuity shows) at
    /// 120 BPM, playing from `at` seconds.
    fn sine_deck(secs: f64, at: f64) -> Deck {
        let sr = 48_000;
        let n = (secs * sr as f64) as usize;
        let s: Vec<f32> = (0..n * 2)
            .map(|i| (std::f32::consts::TAU * 220.0 * (i / 2) as f32 / sr as f32).sin() * 0.5)
            .collect();
        let mut d = Deck::new(sr);
        d.load(
            Arc::new(TrackBuffer::new(5, s, sr)),
            Arc::new(analysis::grid::BeatGrid::constant(120.0, 0.0)),
            0.0,
            [None; HOT_CUES],
            at,
            true,
        );
        d
    }

    /// Render `frames` frames in blocks of 256; returns the left channel.
    fn play_for(d: &mut Deck, p: &DeckParams, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames);
        let mut left = frames;
        while left > 0 {
            let mut buf = vec![[0.0f32; 2]; left.min(256)];
            d.render(&mut buf, p, 1.0, false, &[], 0);
            out.extend(buf.iter().map(|f| f[0]));
            left -= buf.len();
        }
        out
    }

    fn max_step(x: &[f32]) -> f32 {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max)
    }

    /// Largest sample step of a 0.5 · 220 Hz sine at rate 1: 0.0144. A jump
    /// back to the shadow is crossfaded over 2 ms, which adds at most
    /// 1.0 / 96 – a hard jump would step by up to 1.0.
    const SMOOTH: f32 = 0.04;

    #[test]
    fn reverse_plays_backwards_at_the_tempo_without_clicks() {
        let mut d = sine_deck(10.0, 5.0);
        let p = DeckParams::default();
        let mut out = play_for(&mut d, &p, 4_096);
        let at = d.pos;
        d.set_reverse(true);
        out.extend(play_for(&mut d, &p, 48_000));
        assert!((d.pos - (at - 48_000.0)).abs() < 1e-6, "backwards 1 s");
        d.set_reverse(false);
        out.extend(play_for(&mut d, &p, 4_096));
        assert!(d.pos > at - 48_000.0, "forwards again");
        assert!(max_step(&out) < SMOOTH, "click {}", max_step(&out));
    }

    #[test]
    fn brake_stops_after_the_set_time_and_spinback_goes_back_first() {
        let mut d = sine_deck(10.0, 5.0);
        let p = DeckParams::default();
        let mut out = play_for(&mut d, &p, 2_048);
        d.brake(48_000.0, false);
        let mut rates = Vec::new();
        let mut stopped_at = None;
        let mut buf = vec![[0.0f32; 2]; 64];
        for k in 0..1_000 {
            d.render(&mut buf, &p, 1.0, false, &[], 0);
            out.extend(buf.iter().map(|f| f[0]));
            rates.push(d.cur_rate);
            if !d.playing && stopped_at.is_none() {
                stopped_at = Some((k + 1) * 64);
            }
        }
        let t = stopped_at.expect("stopped") as f64 / 48_000.0;
        assert!((t - 1.0).abs() < 0.01, "stopped after {t} s");
        assert!(rates.windows(2).all(|w| w[1] <= w[0] + 1e-12), "slows down");
        assert!(max_step(&out) < SMOOTH, "click {}", max_step(&out));
        // Spinback: backwards first, then a stop.
        let mut d = sine_deck(10.0, 5.0);
        let _ = play_for(&mut d, &p, 2_048);
        let at = d.pos;
        d.brake(24_000.0, true);
        let _ = play_for(&mut d, &p, 2_048);
        assert!(d.pos < at, "spins back");
        let out = play_for(&mut d, &p, 30_000);
        assert!(!d.playing);
        assert!(max_step(&out) < 0.1, "click {}", max_step(&out));
    }

    #[test]
    fn censor_and_slip_loop_return_to_the_shadow() {
        let p = DeckParams::default();
        // Reference: plain playback.
        let mut r = sine_deck(20.0, 2.0);
        let _ = play_for(&mut r, &p, 48_000 * 3);
        // Censor for 1 s, then back.
        let mut d = sine_deck(20.0, 2.0);
        let mut out = play_for(&mut d, &p, 48_000);
        d.set_censor(true);
        out.extend(play_for(&mut d, &p, 48_000));
        assert!(d.pos < 3.0 * 48_000.0 - 40_000.0, "played backwards");
        d.set_censor(false);
        out.extend(play_for(&mut d, &p, 48_000));
        assert!((d.pos - r.pos).abs() <= 1.0, "{} vs {}", d.pos, r.pos);
        assert!(max_step(&out) < SMOOTH, "click {}", max_step(&out));
        // SLIP + a 1-beat loop for 3 s: continues where it would have been.
        let mut d = sine_deck(20.0, 2.0);
        p.slip.set(true);
        let _ = play_for(&mut d, &p, 48_000);
        d.auto_loop(1.0, true);
        let _ = play_for(&mut d, &p, 48_000);
        assert!(d.slip_position().is_some());
        d.reloop_exit();
        let _ = play_for(&mut d, &p, 48_000);
        assert!((d.pos - r.pos).abs() <= 1.0, "{} vs {}", d.pos, r.pos);
        // Without SLIP the loop keeps its place.
        p.slip.set(false);
        let mut d = sine_deck(20.0, 2.0);
        let _ = play_for(&mut d, &p, 48_000);
        d.auto_loop(1.0, true);
        let _ = play_for(&mut d, &p, 48_000);
        d.reloop_exit();
        assert!(d.slip_position().is_none());
        assert!(d.pos < 3.0 * 48_000.0 + 24_000.0, "still in the loop");
    }

    #[test]
    fn slip_hot_cue_held_and_roll_restore_the_loop() {
        let p = DeckParams::default();
        p.slip.set(true);
        let mut r = sine_deck(20.0, 2.0);
        let _ = play_for(&mut r, &p, 48_000 * 2);
        let mut d = sine_deck(20.0, 2.0);
        d.hot_cues[0] = 0.5 * 48_000.0;
        d.slip_mode = true;
        let _ = play_for(&mut d, &p, 48_000);
        d.hot_cue(0, false);
        let _ = play_for(&mut d, &p, 24_000);
        assert!(d.pos < 2.0 * 48_000.0, "plays from the cue");
        d.hot_cue_up(0);
        let _ = play_for(&mut d, &p, 24_000);
        assert!((d.pos - r.pos).abs() <= 1.0, "{} vs {}", d.pos, r.pos);
        // A roll keeps a manual loop that was set before.
        p.slip.set(false);
        let mut d = sine_deck(20.0, 2.0);
        d.loop_in = 48_000.0;
        d.loop_out = 96_000.0;
        d.loop_roll(0.25, true, true);
        assert!(d.loop_active && (d.loop_out - d.loop_in - 6_000.0).abs() < 1.0);
        let _ = play_for(&mut d, &p, 24_000);
        d.loop_roll(0.25, false, true);
        assert_eq!(
            (d.loop_in, d.loop_out, d.loop_active),
            (48_000.0, 96_000.0, false)
        );
        assert!(d.slip_position().is_none());
    }

    #[test]
    fn eq_models_have_their_curves_and_kills_are_real() {
        use crate::dsp::eq_knob_to_gain;
        /// Gain (dB) of the channel strip for a tone with these settings.
        fn gain_db(model: EqModel, hz: f32, knobs: [f32; 3], kills: [bool; 3]) -> f32 {
            let sr = 48_000;
            let n = sr as usize * 2;
            let s: Vec<f32> = (0..n * 2)
                .map(|i| (std::f32::consts::TAU * hz * (i / 2) as f32 / sr as f32).sin() * 0.5)
                .collect();
            let mut d = Deck::new(sr);
            d.load(
                Arc::new(TrackBuffer::new(4, s, sr)),
                Arc::new(analysis::grid::BeatGrid::constant(120.0, 0.0)),
                0.0,
                [None; HOT_CUES],
                0.0,
                true,
            );
            d.eq_model = model as u32;
            let p = DeckParams::default();
            for b in 0..3 {
                p.eq[b].set(eq_knob_to_gain(knobs[b]));
                p.kill[b].set(kills[b]);
            }
            let out = play_for(&mut d, &p, 72_000);
            let tail = &out[48_000..];
            let rms = (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt();
            20.0 * (rms / (0.5 / 2f32.sqrt())).max(1e-6).log10()
        }
        let flat = [0.5; 3];
        let no = [false; 3];
        for m in EqModel::ALL {
            for hz in [50.0, 1_000.0, 10_000.0] {
                let g = gain_db(m, hz, flat, no);
                assert!(g.abs() < 0.3, "{m:?} flat at {hz} Hz: {g} dB");
            }
            // Kills are real kills in every model.
            for (band, hz) in [(0usize, 50.0f32), (1, 800.0), (2, 12_000.0)] {
                let mut k = no;
                k[band] = true;
                let g = gain_db(m, hz, flat, k);
                assert!(g <= -30.0, "{m:?} kill {band} at {hz} Hz: {g} dB");
            }
        }
        // Isolator: the left stop cuts the band completely.
        assert!(gain_db(EqModel::Isolator, 50.0, [0.0, 0.5, 0.5], no) <= -30.0);
        // Classic: −26 dB at the left stop, +6 at the right, gentle curves.
        let c = |hz, k| gain_db(EqModel::Classic, hz, k, no);
        let low = c(30.0, [0.0, 0.5, 0.5]);
        assert!((-27.0..=-19.0).contains(&low), "classic low cut {low}");
        let low_up = c(30.0, [1.0, 0.5, 0.5]);
        assert!((4.5..=6.5).contains(&low_up), "classic low boost {low_up}");
        let mids_kept = c(5_000.0, [0.0, 0.5, 0.5]);
        assert!(mids_kept.abs() < 1.0, "low cut leaves 5 kHz ({mids_kept})");
        let mid = c(1_000.0, [0.5, 0.0, 0.5]);
        assert!((-27.0..=-22.0).contains(&mid), "classic mid cut {mid}");
        let high = c(16_000.0, [0.5, 0.5, 0.0]);
        assert!((-27.0..=-15.0).contains(&high), "classic high cut {high}");
        // Two bands: bass and treble, the mid knob does nothing.
        let t = |hz, k| gain_db(EqModel::TwoBand, hz, k, no);
        let low = t(40.0, [0.0, 0.5, 0.5]);
        assert!((-27.0..=-18.0).contains(&low), "two-band low cut {low}");
        let mid = t(1_000.0, [0.5, 0.0, 0.5]);
        assert!(mid.abs() < 1.0, "two-band ignores the mid knob ({mid})");
        let high = t(12_000.0, [0.5, 0.5, 0.0]);
        assert!((-27.0..=-18.0).contains(&high), "two-band high cut {high}");
    }

    #[test]
    fn switching_the_eq_model_while_playing_does_not_click() {
        use crate::dsp::eq_knob_to_gain;
        let sr = 48_000;
        let n = sr as usize * 3;
        let s: Vec<f32> = (0..n * 2)
            .map(|i| {
                let t = (i / 2) as f32 / sr as f32;
                (std::f32::consts::TAU * 100.0 * t).sin() * 0.4
                    + (std::f32::consts::TAU * 3_000.0 * t).sin() * 0.1
            })
            .collect();
        let mut d = Deck::new(sr);
        d.load(
            Arc::new(TrackBuffer::new(4, s, sr)),
            Arc::new(analysis::grid::BeatGrid::constant(120.0, 0.0)),
            0.0,
            [None; HOT_CUES],
            0.0,
            true,
        );
        let p = DeckParams::default();
        p.eq[0].set(eq_knob_to_gain(0.25));
        p.eq[2].set(eq_knob_to_gain(0.8));
        let mut out = play_for(&mut d, &p, 12_000);
        for m in [
            EqModel::Classic,
            EqModel::TwoBand,
            EqModel::Isolator,
            EqModel::TwoBand,
        ] {
            d.eq_model = m as u32;
            out.extend(play_for(&mut d, &p, 12_000));
        }
        // The signal itself steps by up to ≈ 0.044 per sample.
        let step = max_step(&out[2_000..]);
        assert!(step < 0.08, "jump of {step} when switching");
    }

    #[test]
    fn channel_fx_centre_is_dry_and_the_echo_rings_out() {
        // Same track on two decks: A with the filter, B with Dub Echo.
        let p_a = DeckParams::default();
        let p_b = DeckParams::default();
        let mut a = sine_deck(30.0, 2.0);
        let mut b = sine_deck(30.0, 2.0);
        b.channel_fx = ChannelFx::DubEcho as u32;
        let render = |a: &mut Deck, b: &mut Deck, frames: usize| {
            let (mut oa, mut ob) = (Vec::new(), Vec::new());
            let mut buf = vec![[0.0f32; 2]; 256];
            for _ in 0..frames / 256 {
                a.render(&mut buf, &p_a, 1.0, false, &[], 0);
                oa.extend_from_slice(&buf);
                b.render(&mut buf, &p_b, 1.0, false, &[], 0);
                ob.extend_from_slice(&buf);
            }
            (oa, ob)
        };
        let (oa, ob) = render(&mut a, &mut b, 48_000);
        assert_eq!(oa, ob, "centre: bit-identical");
        // Echo on for a second, then back to the centre: it rings out.
        p_b.filter.set(0.7);
        let _ = render(&mut a, &mut b, 48_000);
        p_b.filter.set(0.0);
        let (oa, ob) = render(&mut a, &mut b, 48_000);
        let diff = oa[4_800..24_000]
            .iter()
            .zip(&ob[4_800..24_000])
            .map(|(x, y)| (x[0] - y[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(diff > 0.01, "echo tail after turning back ({diff})");
        // Once the tail is gone the channel is dry again – exactly.
        let _ = render(&mut a, &mut b, 48_000 * 12);
        let (oa, ob) = render(&mut a, &mut b, 4_096);
        assert_eq!(oa, ob, "bypassed after the tail");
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
            Arc::new(analysis::grid::BeatGrid::constant(120.0, 0.0)),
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
            d.render(&mut buf, p, rate, hq, &[], 0);
            out.extend(buf.iter().map(|f| f[0]));
        }
        out
    }

    #[test]
    fn key_shift_up_one_semitone_without_keylock() {
        let p = DeckParams::default();
        p.key_shift.set(1.0);
        for hq in [true, false] {
            let mut d = deck();
            let out = render(&mut d, &p, 1.0, hq, 1.5);
            // 440 Hz · 2^(1/12) ≈ 466.16 Hz (1 % tolerance).
            let f = zero_cross_freq(&out[19_200..72_000], 48_000.0);
            assert!((f - 466.16).abs() < 4.66, "hq {hq}: pitch {f} Hz");
            // Tempo unchanged: 1.5 s of output moved the playhead 1.5 s.
            assert!((d.pos - 72_000.0).abs() < 1.0, "pos {}", d.pos);
        }
    }

    #[test]
    fn keylock_without_shift_keeps_440_at_rate_1_05() {
        let p = DeckParams::default();
        p.keylock.set(true);
        let mut d = deck();
        let out = render(&mut d, &p, 1.05, true, 1.5);
        let f = zero_cross_freq(&out[19_200..72_000], 48_000.0);
        assert!((f - 440.0).abs() < 4.4, "pitch {f} Hz");
    }

    #[test]
    fn key_shift_changes_are_click_free() {
        // Toggle the shift on and off; consecutive samples never jump.
        let p = DeckParams::default();
        let mut d = deck();
        let mut out = render(&mut d, &p, 1.0, true, 0.3);
        p.key_shift.set(2.0);
        out.extend(render(&mut d, &p, 1.0, true, 0.6));
        p.key_shift.set(0.0);
        out.extend(render(&mut d, &p, 1.0, true, 0.6));
        let max_step = out
            .windows(2)
            .take(80_000)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        // A 440 Hz sine at 0.3 changes by at most ≈ 0.018 per sample.
        assert!(max_step < 0.08, "jump of {max_step}");
        assert!(out.iter().all(|v| v.is_finite()));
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

/// Routing of one effect unit to single stems of a deck (read per block).
#[derive(Debug, Clone, Copy)]
struct StemFxRoute {
    enabled: bool,
    /// Stem bits (vocals, drums, bass, melody) of this deck.
    mask: u32,
    kind: FxKind,
    wet: f32,
    param: f32,
    beats: f32,
}

impl Default for StemFxRoute {
    fn default() -> Self {
        Self {
            enabled: false,
            mask: 0,
            kind: FxKind::Filter,
            wet: 0.0,
            param: 0.0,
            beats: 1.0,
        }
    }
}

impl StemFxRoute {
    fn read(p: &FxParams, deck: usize) -> Self {
        let routed = p.assign.get() & (1 << deck) != 0;
        Self {
            enabled: p.enabled.get(),
            mask: if routed {
                (p.stem_mask.get() >> (4 * deck)) & 0xF
            } else {
                0
            },
            kind: FxKind::from_u32(p.kind.get()),
            wet: p.wet.get(),
            param: p.param.get(),
            beats: p.beats.get(),
        }
    }
}

#[cfg(test)]
mod stem_cost {
    //! Rough CPU cost of the stem path:
    //! `cargo test --release -p core-audio stem_cost -- --ignored --nocapture`
    use super::tests_support::deck_with_stems_for_bench;
    use super::*;

    fn time(d: &mut Deck, p: &DeckParams, secs: usize) -> f64 {
        let mut buf = vec![[0.0f32; 2]; 512];
        let t0 = std::time::Instant::now();
        for _ in 0..(secs * 48_000 / 512) {
            d.render(&mut buf, p, 1.0, false, &[], 0);
        }
        t0.elapsed().as_secs_f64()
    }

    #[test]
    #[ignore]
    fn measure() {
        let secs = 20;
        let p = DeckParams::default();
        let mut d = deck_with_stems_for_bench(secs as f64 + 1.0);
        let plain = time(&mut d, &p, secs);
        let mut d = deck_with_stems_for_bench(secs as f64 + 1.0);
        p.stems[0].set(0.8);
        let volume = time(&mut d, &p, secs);
        let mut d = deck_with_stems_for_bench(secs as f64 + 1.0);
        for (k, f) in p.stem_filter.iter().enumerate() {
            f.set(if k % 2 == 0 { -0.5 } else { 0.5 });
        }
        let filters = time(&mut d, &p, secs);
        let pct = |t: f64| t / secs as f64 * 100.0;
        eprintln!(
            "{secs} s audio, one deck: original {:.3} s ({:.2} % of one core), stem volume {:.3} s ({:.2} %), 4 stem filters {:.3} s ({:.2} %)",
            plain,
            pct(plain),
            volume,
            pct(volume),
            filters,
            pct(filters)
        );
    }
}

#[cfg(test)]
mod key_shift_cost {
    //! Rough CPU cost of key shift (Signalsmith path without keylock):
    //! `cargo test --release -p core-audio key_shift_cost -- --ignored --nocapture`
    use super::tests_support::deck_with_stems_for_bench;
    use super::*;

    fn time(d: &mut Deck, p: &DeckParams, hq: bool, secs: usize) -> f64 {
        let mut buf = vec![[0.0f32; 2]; 512];
        let t0 = std::time::Instant::now();
        for _ in 0..(secs * 48_000 / 512) {
            d.render(&mut buf, p, 1.0, hq, &[], 0);
        }
        t0.elapsed().as_secs_f64()
    }

    #[test]
    #[ignore]
    fn measure() {
        let secs = 20;
        let p = DeckParams::default();
        let mut d = deck_with_stems_for_bench(secs as f64 + 1.0);
        let _ = d.take_stems();
        let plain = time(&mut d, &p, true, secs);
        p.key_shift.set(1.0);
        let mut d = deck_with_stems_for_bench(secs as f64 + 1.0);
        let _ = d.take_stems();
        let hq = time(&mut d, &p, true, secs);
        let mut d = deck_with_stems_for_bench(secs as f64 + 1.0);
        let _ = d.take_stems();
        let simple = time(&mut d, &p, false, secs);
        let pct = |t: f64| t / secs as f64 * 100.0;
        eprintln!(
            "{secs} s audio, one deck: no shift {:.2} %, key shift HQ (Signalsmith) {:.2} %, key shift simple shifter {:.2} % of one core",
            pct(plain),
            pct(hq),
            pct(simple)
        );
    }
}
