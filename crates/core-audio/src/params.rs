//! Shared, lock-free parameter and status blocks.
//!
//! * **Parameters** (`DeckParams`, `MixerParams`, `FxParams`) are written by
//!   the GUI/MIDI threads and read by the audio callback once per block.
//! * **Status** (`DeckStatus`, `MasterStatus`) is written by the audio
//!   callback and read by the GUI for displays and meters.
//!
//! Everything is made of atomics, so neither side ever waits for the other.

use crate::atomic::{AtomicF32, AtomicF64, AtomicU32Cell, AtomicU64Cell, Flag};
use crate::{HOT_CUES, NUM_DECKS, NUM_FX_UNITS};

/// Crossfader assignment of a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XfaderAssign {
    /// Left side of the crossfader.
    A = 0,
    /// Not affected by the crossfader.
    Thru = 1,
    /// Right side of the crossfader.
    B = 2,
}

impl XfaderAssign {
    /// Decode from the stored integer.
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::A,
            2 => Self::B,
            _ => Self::Thru,
        }
    }
}

/// Parameters of one deck / mixer channel.
#[derive(Debug)]
pub struct DeckParams {
    /// Channel trim, linear gain (1.0 = 0 dB).
    pub gain: AtomicF32,
    /// EQ band gains (low, mid, high), linear.
    pub eq: [AtomicF32; 3],
    /// EQ kill switches (low, mid, high).
    pub kill: [Flag; 3],
    /// Channel fader position 0..1.
    pub fader: AtomicF32,
    /// Channel knob −1 … 0 (off) … +1: the sweep filter (left low-pass,
    /// right high-pass) or the channel effect chosen in the mixer.
    pub filter: AtomicF32,
    /// Pre-fader listen (headphone cue).
    pub pfl: Flag,
    /// Pitch fader position −1..1 (scaled by `pitch_range`).
    pub pitch: AtomicF32,
    /// Pitch fader range, e.g. 0.08 for ±8 %.
    pub pitch_range: AtomicF32,
    /// Temporary pitch bend (nudge), e.g. ±0.04.
    pub bend: AtomicF32,
    /// Keep the musical key when the tempo changes.
    pub keylock: Flag,
    /// Crossfader assignment ([`XfaderAssign`] as integer).
    pub xfader_assign: AtomicU32Cell,
    /// Timecode vinyl controls this deck (relative mode).
    pub vinyl: Flag,
    /// Turntable speed from the timecode decoder (1 = normal, < 0 = reverse).
    pub vinyl_speed: AtomicF32,
    /// Timecode signal quality 0..1.
    pub vinyl_signal: AtomicF32,
    /// Timecode mode: 0 = absolute, 1 = relative, 2 = internal (see `TcMode`).
    pub tc_mode: AtomicU32Cell,
    /// Absolute record position in seconds (< 0 = not known).
    pub tc_pos: AtomicF64,
    /// Seconds left until the lead-out of the record (< 0 = not known).
    pub tc_remaining: AtomicF32,
    /// Confidence of the absolute position 0..1.
    pub tc_abs_quality: AtomicF32,
    /// Set when the deck left absolute mode by itself (record end).
    pub tc_auto_switched: Flag,
    /// Recent carrier samples for the X/Y scope (L, R interleaved).
    pub tc_scope: [AtomicF32; 128],
    /// Write index into `tc_scope` (in pairs).
    pub tc_scope_idx: AtomicU32Cell,
    /// The deck plays a live input instead of a track.
    pub live: Flag,
    /// Input gain of the live deck in dB.
    pub live_gain_db: AtomicF32,
    /// Peak level of the live input 0..1 (display).
    pub live_level: AtomicF32,
    /// The live input clipped.
    pub live_clip: Flag,
    /// Tempo found by the live beat tracker (0 = none).
    pub live_bpm: AtomicF32,
    /// Confidence of the live tempo 0..1.
    pub live_conf: AtomicF32,
    /// Beat phase of the live input 0..1 (display).
    pub live_phase: AtomicF32,
    /// Stem volumes 0..1: vocals, drums, bass, melody (used once stems exist).
    pub stems: [AtomicF32; 4],
    /// Stem filters −1 (low-pass) … 0 (off) … +1 (high-pass), same order.
    pub stem_filter: [AtomicF32; 4],
    /// Key shift in semitones (−12 … +12, 0 = original key).
    pub key_shift: AtomicF32,
    /// Automix volume multiplier (1 = untouched; written by the engine).
    pub auto_vol: AtomicF32,
    /// Automix EQ multipliers low/mid/high (1 = untouched).
    pub auto_eq: [AtomicF32; 3],
    /// Automix high-pass added to the filter (0 = none).
    pub auto_hpf: AtomicF32,
    /// Jog wheel touched (or the mouse holds the waveform): scratch mode.
    pub jog_touch: Flag,
    /// Platter movement in seconds of track that the engine has not played
    /// yet (added by MIDI/GUI while touched, taken by the audio thread).
    pub jog_delta: AtomicF64,
    /// SLIP: scratches, loops, held hot cues and reverse leave the track in
    /// time (a shadow position plays on; the deck jumps back to it).
    pub slip: Flag,
}

impl Default for DeckParams {
    fn default() -> Self {
        Self {
            gain: AtomicF32::new(1.0),
            eq: [
                AtomicF32::new(1.0),
                AtomicF32::new(1.0),
                AtomicF32::new(1.0),
            ],
            kill: Default::default(),
            fader: AtomicF32::new(1.0),
            filter: AtomicF32::new(0.0),
            pfl: Flag::new(false),
            pitch: AtomicF32::new(0.0),
            pitch_range: AtomicF32::new(0.08),
            bend: AtomicF32::new(0.0),
            keylock: Flag::new(false),
            xfader_assign: AtomicU32Cell::new(1),
            vinyl: Flag::new(false),
            vinyl_speed: AtomicF32::new(0.0),
            vinyl_signal: AtomicF32::new(0.0),
            tc_mode: AtomicU32Cell::new(1),
            tc_pos: AtomicF64::new(-1.0),
            tc_remaining: AtomicF32::new(-1.0),
            tc_abs_quality: AtomicF32::new(0.0),
            tc_auto_switched: Flag::new(false),
            tc_scope: std::array::from_fn(|_| AtomicF32::new(0.0)),
            tc_scope_idx: AtomicU32Cell::new(0),
            live: Flag::new(false),
            live_gain_db: AtomicF32::new(0.0),
            live_level: AtomicF32::new(0.0),
            live_clip: Flag::new(false),
            live_bpm: AtomicF32::new(0.0),
            live_conf: AtomicF32::new(0.0),
            live_phase: AtomicF32::new(0.0),
            stems: std::array::from_fn(|_| AtomicF32::new(1.0)),
            stem_filter: std::array::from_fn(|_| AtomicF32::new(0.0)),
            key_shift: AtomicF32::new(0.0),
            auto_vol: AtomicF32::new(1.0),
            auto_eq: std::array::from_fn(|_| AtomicF32::new(1.0)),
            auto_hpf: AtomicF32::new(0.0),
            jog_touch: Flag::new(false),
            jog_delta: AtomicF64::new(0.0),
            slip: Flag::new(false),
        }
    }
}

impl DeckParams {
    /// Timecode vinyl drives the deck (vinyl on and mode not "internal").
    pub fn vinyl_on(&self) -> bool {
        self.vinyl.get() && self.tc_mode.get() != 2
    }

    /// Automix multipliers back to neutral.
    pub fn reset_auto(&self) {
        self.auto_vol.set(1.0);
        for e in &self.auto_eq {
            e.set(1.0);
        }
        self.auto_hpf.set(0.0);
    }

    /// Are the Automix multipliers neutral?
    pub fn auto_neutral(&self) -> bool {
        self.auto_vol.get() == 1.0
            && self.auto_eq.iter().all(|e| e.get() == 1.0)
            && self.auto_hpf.get() == 0.0
    }

    /// Tempo ratio from pitch fader and bend (1.0 = original tempo).
    pub fn tempo_ratio(&self) -> f64 {
        1.0 + self.pitch.get() as f64 * self.pitch_range.get() as f64 + self.bend.get() as f64
    }
}

/// Status of the running Automix transition (written by the engine).
#[derive(Debug, Default)]
pub struct AutomixStatus {
    /// Id of the current plan (0 = none yet).
    pub plan_id: AtomicU32Cell,
    /// Phase, see [`crate::automix::phase`].
    pub phase: AtomicU32Cell,
    /// Progress of the transition 0..1.
    pub progress: AtomicF32,
    /// Outgoing deck of the current plan.
    pub outgoing: AtomicU32Cell,
    /// Incoming deck of the current plan.
    pub incoming: AtomicU32Cell,
}

impl AutomixStatus {
    /// Copy the status of `o` (the sandbox hands the master's transition
    /// status back and forth with its frozen block).
    pub fn copy_from(&self, o: &AutomixStatus) {
        self.plan_id.set(o.plan_id.get());
        self.phase.set(o.phase.get());
        self.progress.set(o.progress.get());
        self.outgoing.set(o.outgoing.get());
        self.incoming.set(o.incoming.get());
    }
}

/// Master section parameters.
#[derive(Debug)]
pub struct MixerParams {
    /// Crossfader −1 (A) … +1 (B).
    pub crossfader: AtomicF32,
    /// Crossfader curve 0 (linear) … 0.5 (constant power) … 1 (sharp cut).
    pub xfader_curve: AtomicF32,
    /// Master volume, linear.
    pub master_volume: AtomicF32,
    /// Headphone mix 0 (cue only) … 1 (master only).
    pub cue_mix: AtomicF32,
    /// Headphone volume, linear.
    pub cue_volume: AtomicF32,
    /// Split cue mode for stereo outputs: left = cue (mono), right = master (mono).
    pub cue_split: Flag,
    /// The master is not sent to the sound card (network only); the tap,
    /// recording and broadcast still get it.
    pub master_mute: Flag,
    /// First output channel (0-based) of the master pair.
    pub master_channel: AtomicU32Cell,
    /// First output channel (0-based) of the headphone pair; `u32::MAX` = none.
    pub cue_channel: AtomicU32Cell,
    /// Soft limiter on the master bus.
    pub limiter: Flag,
    /// Quantize hot cues, loops and jumps to the beatgrid.
    pub quantize: Flag,
    /// Keylock quality: Signalsmith Stretch (true) or the light built-in shifter.
    pub keylock_hq: Flag,
    /// Length of BRAKE / SPINBACK: beats if `brake_in_beats`, else seconds.
    pub brake_len: AtomicF32,
    /// `brake_len` counts beats (of the deck at its tempo).
    pub brake_in_beats: Flag,
    /// Channel effect of the channel knobs ([`crate::color_fx::ChannelFx`]
    /// as integer, the same for all channels).
    pub channel_fx: AtomicU32Cell,
    /// EQ model of all channels ([`crate::dsp::EqModel`] as integer).
    pub eq_model: AtomicU32Cell,
}

impl Default for MixerParams {
    fn default() -> Self {
        Self {
            crossfader: AtomicF32::new(0.0),
            xfader_curve: AtomicF32::new(0.5),
            master_volume: AtomicF32::new(0.8),
            cue_mix: AtomicF32::new(0.0),
            cue_volume: AtomicF32::new(0.8),
            cue_split: Flag::new(false),
            master_mute: Flag::new(false),
            master_channel: AtomicU32Cell::new(0),
            cue_channel: AtomicU32Cell::new(u32::MAX),
            limiter: Flag::new(true),
            quantize: Flag::new(true),
            keylock_hq: Flag::new(true),
            brake_len: AtomicF32::new(1.0),
            brake_in_beats: Flag::new(false),
            channel_fx: AtomicU32Cell::new(0),
            eq_model: AtomicU32Cell::new(0),
        }
    }
}

/// Parameters of one effect unit.
#[derive(Debug)]
pub struct FxParams {
    /// Unit on/off.
    pub enabled: Flag,
    /// Effect type ([`crate::fx::FxKind`] as integer).
    pub kind: AtomicU32Cell,
    /// Dry/wet 0..1.
    pub wet: AtomicF32,
    /// Effect specific parameter 0..1 (feedback, resonance, depth …).
    pub param: AtomicF32,
    /// Beat multiplier for time based effects (e.g. 0.25 … 8).
    pub beats: AtomicF32,
    /// Bit mask of decks routed through this unit (bit 0 = deck A).
    pub assign: AtomicU32Cell,
    /// Stem routing: 4 bits per deck (bit `4·deck + stem`, stems in the
    /// order vocals, drums, bass, melody). If a routed deck has stem bits set
    /// and its stems are ready, only those stems go through the unit.
    pub stem_mask: AtomicU32Cell,
}

impl FxParams {
    pub(crate) fn new(unit: usize) -> Self {
        Self {
            enabled: Flag::new(false),
            kind: AtomicU32Cell::new(if unit == 0 { 1 } else { 2 }),
            wet: AtomicF32::new(0.5),
            param: AtomicF32::new(0.5),
            beats: AtomicF32::new(0.75),
            assign: AtomicU32Cell::new(1 << unit.min(NUM_DECKS - 1)),
            stem_mask: AtomicU32Cell::new(0),
        }
    }
}

/// What the audio thread reports about one deck.
#[derive(Debug)]
pub struct DeckStatus {
    /// Id of the loaded track (0 = empty).
    pub track_id: AtomicU64Cell,
    /// Play position in seconds.
    pub position: AtomicF64,
    /// Track length in seconds.
    pub duration: AtomicF64,
    /// Is the deck playing?
    pub playing: Flag,
    /// Current tempo ratio (after sync).
    pub tempo: AtomicF64,
    /// Effective BPM (track BPM × tempo).
    pub bpm: AtomicF64,
    /// Cue point in seconds.
    pub cue_point: AtomicF64,
    /// Hot cue positions in seconds (negative = unset).
    pub hot_cues: [AtomicF64; HOT_CUES],
    /// Loop start in seconds (negative = unset).
    pub loop_in: AtomicF64,
    /// Loop end in seconds (negative = unset).
    pub loop_out: AtomicF64,
    /// Loop currently active.
    pub loop_active: Flag,
    /// Sync lock enabled.
    pub sync: Flag,
    /// This deck is the tempo leader.
    pub leader: Flag,
    /// Peak level (pre-fader, post-EQ) since the GUI last read it, left/right.
    pub peak: [AtomicF32; 2],
    /// Incremented whenever hot cues or the cue point change (GUI persists them).
    pub cue_revision: AtomicU64Cell,
    /// Beat phase 0..1 (for the beat indicator).
    pub beat_phase: AtomicF32,
    /// Stems are available for the loaded track.
    pub stems_ready: Flag,
    /// Stem peak levels since the GUI last read them (vocals, drums, bass, melody).
    pub stem_peak: [AtomicF32; 4],
    /// Seqlock counter guarding `position` + `pos_stamp_ns` + `speed` (odd = writing).
    pub pos_seq: AtomicU64Cell,
    /// Time of the last position update in ns since [`Shared::epoch`].
    pub pos_stamp_ns: AtomicU64Cell,
    /// Playback speed (tempo × bend, 0 when stopped) at the last update.
    pub speed: AtomicF64,
    /// Slip shadow position in seconds (negative = not running).
    pub slip_position: AtomicF64,
    /// Plays backwards (REVERSE or CENSOR).
    pub reverse: Flag,
    /// CENSOR held.
    pub censor: Flag,
    /// Brake or spinback running.
    pub braking: Flag,
    /// Hand on the platter (jog or mouse).
    pub scratching: Flag,
    /// A start on a beat of another deck is armed (Automix, Mix Point Link).
    pub armed: Flag,
}

impl Default for DeckStatus {
    fn default() -> Self {
        Self {
            track_id: AtomicU64Cell::new(0),
            position: AtomicF64::new(0.0),
            duration: AtomicF64::new(0.0),
            playing: Flag::new(false),
            tempo: AtomicF64::new(1.0),
            bpm: AtomicF64::new(0.0),
            cue_point: AtomicF64::new(0.0),
            hot_cues: std::array::from_fn(|_| AtomicF64::new(-1.0)),
            loop_in: AtomicF64::new(-1.0),
            loop_out: AtomicF64::new(-1.0),
            loop_active: Flag::new(false),
            sync: Flag::new(false),
            leader: Flag::new(false),
            peak: Default::default(),
            cue_revision: AtomicU64Cell::new(0),
            beat_phase: AtomicF32::new(0.0),
            stems_ready: Flag::new(false),
            stem_peak: Default::default(),
            pos_seq: AtomicU64Cell::new(0),
            pos_stamp_ns: AtomicU64Cell::new(0),
            speed: AtomicF64::new(0.0),
            slip_position: AtomicF64::new(-1.0),
            reverse: Flag::new(false),
            censor: Flag::new(false),
            braking: Flag::new(false),
            scratching: Flag::new(false),
            armed: Flag::new(false),
        }
    }
}

/// What the audio thread reports about the master bus and the stream.
#[derive(Debug, Default)]
pub struct MasterStatus {
    /// Master peak since last read (left/right).
    pub peak: [AtomicF32; 2],
    /// Headphone bus peak since last read.
    pub cue_peak: AtomicF32,
    /// Running sample rate.
    pub sample_rate: AtomicU32Cell,
    /// Frames of the last callback.
    pub block_frames: AtomicU32Cell,
    /// Output channels of the stream.
    pub channels: AtomicU32Cell,
    /// Callback load: processing time / buffer duration (0..1+).
    pub load: AtomicF32,
    /// Highest load seen since the GUI last read it.
    pub load_peak: AtomicF32,
    /// Number of callbacks processed.
    pub callbacks: AtomicU64Cell,
    /// Late callbacks / buffer underruns detected (audible glitches).
    pub xruns: AtomicU64Cell,
    /// Callbacks whose processing took longer than the buffer duration.
    pub overloads: AtomicU64Cell,
    /// Frames the recorder lost because the disk could not keep up.
    pub rec_dropped: AtomicU64Cell,
    /// Frames the callback could not hand to the master tap.
    pub tap_dropped: AtomicU64Cell,
    /// Recording is running (set by the recorder thread).
    pub recording: Flag,
    /// The audio thread runs with real-time priority.
    pub rt_priority: Flag,
    /// Frames recorded.
    pub rec_frames: AtomicU64Cell,
    /// The driver reported that the output device is gone.
    pub device_lost: Flag,
}

/// Everything shared between the threads, behind one `Arc`.
#[derive(Debug)]
pub struct Shared {
    /// Per-deck parameters.
    pub decks: [DeckParams; NUM_DECKS],
    /// Per-deck status.
    pub deck_status: [DeckStatus; NUM_DECKS],
    /// Mixer parameters.
    pub mixer: MixerParams,
    /// Effect units.
    pub fx: [FxParams; NUM_FX_UNITS],
    /// Master/stream status.
    pub master: MasterStatus,
    /// The sandbox is on (set by the audio thread).
    pub sandbox_on: Flag,
    /// Sampler settings.
    pub sampler: SamplerParams,
    /// Sampler status.
    pub sampler_status: SamplerStatus,
    /// Automix transition status.
    pub automix: AutomixStatus,
    /// Library preview status.
    pub preview: crate::preview::PreviewStatus,
    /// Beat and tempo of the sync master, once per callback (MIDI Clock,
    /// Link). Always the real master, also during the sandbox.
    pub clock: crate::clock::ClockShared,
    /// Sample buses of the live inputs: one per deck plus the microphone.
    pub live_bus: [crate::live::LiveBus; NUM_DECKS + 1],
    /// Settings of the live inputs.
    pub live: crate::live::LiveParams,
    /// Microphone channel.
    pub mic: crate::live::MicParams,
    /// Common time base for position timestamps (audio and GUI threads).
    pub epoch: std::time::Instant,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            decks: Default::default(),
            deck_status: Default::default(),
            mixer: MixerParams::default(),
            fx: std::array::from_fn(FxParams::new),
            master: MasterStatus::default(),
            sandbox_on: Flag::new(false),
            sampler: SamplerParams::default(),
            sampler_status: SamplerStatus::default(),
            automix: AutomixStatus::default(),
            preview: Default::default(),
            clock: Default::default(),
            live_bus: std::array::from_fn(|_| crate::live::LiveBus::new()),
            live: Default::default(),
            mic: Default::default(),
            epoch: std::time::Instant::now(),
        }
    }
}

impl Shared {
    /// Initialise sensible crossfader assignments (deck A left, deck B right).
    pub fn new() -> Self {
        let s = Self::default();
        // A and C left, B and D right.
        for (d, p) in s.decks.iter().enumerate() {
            p.xfader_assign.set(if d % 2 == 0 {
                XfaderAssign::A as u32
            } else {
                XfaderAssign::B as u32
            });
        }
        s
    }
}

/// A consistent playhead sample taken by the audio thread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionSnapshot {
    /// Position in seconds at the end of the last callback.
    pub position: f64,
    /// When it was published (ns since [`Shared::epoch`]).
    pub stamp_ns: u64,
    /// Playback speed (seconds of track per second), 0 when stopped.
    pub speed: f64,
}

impl DeckStatus {
    /// Publish position, timestamp and speed together (audio thread).
    /// Lock-free seqlock: readers retry while a write is in progress.
    pub fn write_position(&self, position: f64, stamp_ns: u64, speed: f64) {
        let s = self.pos_seq.get();
        self.pos_seq.set(s.wrapping_add(1));
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
        self.position.set(position);
        self.pos_stamp_ns.set(stamp_ns);
        self.speed.set(speed);
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
        self.pos_seq.set(s.wrapping_add(2));
    }

    /// Read a consistent snapshot (GUI thread).
    pub fn read_position(&self) -> PositionSnapshot {
        loop {
            let a = self.pos_seq.get();
            std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            let snap = PositionSnapshot {
                position: self.position.get(),
                stamp_ns: self.pos_stamp_ns.get(),
                speed: self.speed.get(),
            };
            std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            if a.is_multiple_of(2) && self.pos_seq.get() == a {
                return snap;
            }
            std::hint::spin_loop();
        }
    }
}

/// Estimate the playhead for "now" from a snapshot (GUI thread).
///
/// The position is advanced by the elapsed time × speed, but never further
/// than one audio buffer past the snapshot, so a late callback makes the
/// display wait instead of overshooting and jumping back.
pub fn extrapolate(snap: PositionSnapshot, now_ns: u64, max_ahead_sec: f64) -> f64 {
    let elapsed = now_ns.saturating_sub(snap.stamp_ns) as f64 * 1e-9;
    snap.position + snap.speed * elapsed.min(max_ahead_sec.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_roundtrip_and_extrapolation() {
        let st = DeckStatus::default();
        st.write_position(10.0, 1_000_000_000, 1.04);
        let s = st.read_position();
        assert_eq!(s.position, 10.0);
        assert_eq!(s.stamp_ns, 1_000_000_000);
        // 5 ms later at 1.04× → +5.2 ms of track.
        let p = extrapolate(s, 1_005_000_000, 0.010);
        assert!((p - 10.0052).abs() < 1e-9);
        // Clamped to one buffer (10 ms) when the next callback is late.
        let p = extrapolate(s, 1_050_000_000, 0.010);
        assert!((p - 10.0104).abs() < 1e-9);
        // Stopped decks don't move.
        st.write_position(3.0, 0, 0.0);
        assert_eq!(extrapolate(st.read_position(), 9_000_000_000, 0.01), 3.0);
    }
}

// ---------------------------------------------------------------------------
// Sampler
// ---------------------------------------------------------------------------

/// Number of sampler slots (2 pages of 8 pads).
pub const SAMPLER_SLOTS: usize = 16;

/// Bit in [`FxParams::assign`] that routes an effect unit to the sampler.
pub const SAMPLER_FX_BIT: u32 = 1 << 16;

/// How a sampler slot plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SampleMode {
    /// Plays once completely.
    #[default]
    OneShot = 0,
    /// Plays while the pad is held.
    Gate = 1,
    /// Loops until pressed again.
    Loop = 2,
}

impl SampleMode {
    /// From the stored integer.
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => SampleMode::Gate,
            2 => SampleMode::Loop,
            _ => SampleMode::OneShot,
        }
    }
}

/// Settings of one sampler slot.
#[derive(Debug)]
pub struct SamplerSlotParams {
    /// Volume 0..1.
    pub volume: AtomicF32,
    /// [`SampleMode`] as integer.
    pub mode: AtomicU32Cell,
    /// Stretch loops to the tempo of the sync master.
    pub sync: Flag,
    /// Length of the sample in beats (for sync and quantized starts).
    pub beats: AtomicF32,
}

impl Default for SamplerSlotParams {
    fn default() -> Self {
        Self {
            volume: AtomicF32::new(1.0),
            mode: AtomicU32Cell::new(0),
            sync: Flag::new(false),
            beats: AtomicF32::new(4.0),
        }
    }
}

/// Sampler channel and slot settings (GUI → audio thread).
#[derive(Debug)]
pub struct SamplerParams {
    /// The slots.
    pub slots: [SamplerSlotParams; SAMPLER_SLOTS],
    /// Channel volume 0..1.
    pub volume: AtomicF32,
    /// Channel sweep filter −1 … 0 … +1.
    pub filter: AtomicF32,
    /// Headphone cue.
    pub pfl: Flag,
}

impl Default for SamplerParams {
    fn default() -> Self {
        Self {
            slots: Default::default(),
            volume: AtomicF32::new(0.8),
            filter: AtomicF32::new(0.0),
            pfl: Flag::new(false),
        }
    }
}

/// What the audio thread reports about one slot.
#[derive(Debug, Default)]
pub struct SamplerSlotStatus {
    /// A sample is loaded.
    pub loaded: Flag,
    /// Playing (or fading out).
    pub playing: Flag,
    /// Waiting for a quantized start.
    pub waiting: Flag,
    /// Play position 0..1.
    pub position: AtomicF32,
}

/// Sampler status for the GUI.
#[derive(Debug, Default)]
pub struct SamplerStatus {
    /// Per slot.
    pub slots: [SamplerSlotStatus; SAMPLER_SLOTS],
    /// Channel peak (L/R) since the GUI last read it.
    pub peak: [AtomicF32; 2],
    /// Sample recording state ([`crate::capture::state`]).
    pub rec_state: AtomicU32Cell,
    /// Frames recorded so far.
    pub rec_frames: AtomicU64Cell,
    /// Target length in frames (0 = free).
    pub rec_target: AtomicU64Cell,
    /// Incremented whenever a recording ends.
    pub rec_seq: AtomicU64Cell,
    /// The 60 s buffer ran full.
    pub rec_overflow: Flag,
    /// A preview is playing (headphones only).
    pub preview_playing: Flag,
}

// ---------------------------------------------------------------------------
// Sandbox: a frozen copy of the parameters
// ---------------------------------------------------------------------------

fn cp_f32(to: &AtomicF32, from: &AtomicF32) {
    to.set(from.get());
}

fn cp_flag(to: &Flag, from: &Flag) {
    to.set(from.get());
}

fn cp_u32(to: &AtomicU32Cell, from: &AtomicU32Cell) {
    to.set(from.get());
}

impl DeckParams {
    /// Copy every parameter. Momentary things (jog touch, jog steps, bend)
    /// are left neutral: a held gesture must not go on without the hand.
    fn copy_from(&self, o: &DeckParams) {
        cp_f32(&self.gain, &o.gain);
        for (a, b) in self.eq.iter().zip(&o.eq) {
            cp_f32(a, b);
        }
        for (a, b) in self.kill.iter().zip(&o.kill) {
            cp_flag(a, b);
        }
        cp_f32(&self.fader, &o.fader);
        cp_f32(&self.filter, &o.filter);
        cp_flag(&self.pfl, &o.pfl);
        cp_f32(&self.pitch, &o.pitch);
        cp_f32(&self.pitch_range, &o.pitch_range);
        self.bend.set(0.0);
        cp_flag(&self.keylock, &o.keylock);
        cp_u32(&self.xfader_assign, &o.xfader_assign);
        cp_flag(&self.vinyl, &o.vinyl);
        cp_f32(&self.vinyl_speed, &o.vinyl_speed);
        cp_f32(&self.vinyl_signal, &o.vinyl_signal);
        cp_flag(&self.live, &o.live);
        cp_f32(&self.live_gain_db, &o.live_gain_db);
        cp_u32(&self.tc_mode, &o.tc_mode);
        for (a, b) in self.stems.iter().zip(&o.stems) {
            cp_f32(a, b);
        }
        for (a, b) in self.stem_filter.iter().zip(&o.stem_filter) {
            cp_f32(a, b);
        }
        cp_f32(&self.key_shift, &o.key_shift);
        cp_f32(&self.auto_vol, &o.auto_vol);
        for (a, b) in self.auto_eq.iter().zip(&o.auto_eq) {
            cp_f32(a, b);
        }
        cp_f32(&self.auto_hpf, &o.auto_hpf);
        self.jog_touch.set(false);
        self.jog_delta.set(0.0);
        cp_flag(&self.slip, &o.slip);
    }
}

impl Shared {
    /// A parameter set sharing the time base `epoch` (for the sandbox's
    /// frozen copy). Allocates: create it outside the audio thread.
    pub fn with_epoch(epoch: std::time::Instant) -> Self {
        Self {
            epoch,
            ..Self::new()
        }
    }

    /// Copy all parameters (not the status) from `o`. No allocation.
    pub fn copy_params_from(&self, o: &Shared) {
        for (a, b) in self.decks.iter().zip(&o.decks) {
            a.copy_from(b);
        }
        let (m, n) = (&self.mixer, &o.mixer);
        cp_f32(&m.crossfader, &n.crossfader);
        cp_f32(&m.xfader_curve, &n.xfader_curve);
        cp_f32(&m.master_volume, &n.master_volume);
        cp_f32(&m.cue_mix, &n.cue_mix);
        cp_f32(&m.cue_volume, &n.cue_volume);
        cp_flag(&m.cue_split, &n.cue_split);
        cp_flag(&m.master_mute, &n.master_mute);
        cp_u32(&m.master_channel, &n.master_channel);
        cp_u32(&m.cue_channel, &n.cue_channel);
        cp_flag(&m.limiter, &n.limiter);
        cp_flag(&m.quantize, &n.quantize);
        cp_flag(&m.keylock_hq, &n.keylock_hq);
        cp_f32(&m.brake_len, &n.brake_len);
        cp_flag(&m.brake_in_beats, &n.brake_in_beats);
        cp_u32(&m.channel_fx, &n.channel_fx);
        cp_u32(&m.eq_model, &n.eq_model);
        for (a, b) in self.fx.iter().zip(&o.fx) {
            cp_flag(&a.enabled, &b.enabled);
            cp_u32(&a.kind, &b.kind);
            cp_f32(&a.wet, &b.wet);
            cp_f32(&a.param, &b.param);
            cp_f32(&a.beats, &b.beats);
            cp_u32(&a.assign, &b.assign);
            cp_u32(&a.stem_mask, &b.stem_mask);
        }
        for (a, b) in self.sampler.slots.iter().zip(&o.sampler.slots) {
            cp_f32(&a.volume, &b.volume);
            cp_u32(&a.mode, &b.mode);
            cp_flag(&a.sync, &b.sync);
            cp_f32(&a.beats, &b.beats);
        }
        cp_f32(&self.sampler.volume, &o.sampler.volume);
        cp_f32(&self.sampler.filter, &o.sampler.filter);
        cp_flag(&self.sampler.pfl, &o.sampler.pfl);
        self.master.sample_rate.set(o.master.sample_rate.get());
    }
}
