//! Discrete commands sent from the GUI/MIDI threads to the audio thread
//! through a lock-free single-producer/single-consumer ring buffer (`rtrb`).
//!
//! Continuous controls (faders, knobs) do **not** go through this queue; they
//! are plain atomics in [`crate::params`].

use std::sync::Arc;

use crate::sampler::SampleBuffer;
use crate::track::TrackBuffer;
use crate::HOT_CUES;

/// A command for the audio engine.
#[derive(Debug, Clone)]
pub enum Command {
    /// Put a decoded track on a deck.
    Load {
        /// Deck index.
        deck: usize,
        /// The decoded audio.
        track: Arc<TrackBuffer>,
        /// Beatgrid of the track (empty = tempo unknown).
        grid: Arc<analysis::grid::BeatGrid>,
        /// Main cue point in seconds.
        cue_point: f64,
        /// Stored hot cues in seconds.
        hot_cues: [Option<f64>; HOT_CUES],
        /// Start position in seconds.
        start_at: f64,
        /// Start playing right away.
        play: bool,
    },
    /// Remove the track from a deck.
    Eject(usize),
    /// Sandbox on or off (see [`crate::sandbox`]).
    Sandbox(bool),
    /// Marker: the **next** command goes to the real master even while the
    /// sandbox is on (Automix, Mix Point Link). Sent together with its
    /// command by [`Controller::send_master`]; no allocation, no box.
    ToMaster,
    /// Set a deck's main cue and hot cues (seconds); reaches the master
    /// even while the sandbox is on.
    SetCues {
        /// Deck index.
        deck: usize,
        /// Main cue.
        cue_point: f64,
        /// Hot cues.
        hot_cues: [Option<f64>; HOT_CUES],
    },
    /// Start `deck` exactly when the beat index of `reference` reaches
    /// `beat` (sample-accurate, independent of the GUI). With `sync` the
    /// deck follows the tempo of `reference` from then on. Cancelled by
    /// play/pause/cue/load/eject on the deck.
    StartAtBeat {
        /// Deck to start.
        deck: usize,
        /// Deck whose beats count (playing).
        reference: usize,
        /// Beat index of `reference` (0 = its first downbeat).
        beat: f64,
        /// Follow the tempo of `reference`.
        sync: bool,
    },
    /// Run an Automix transition (replaces a running one).
    AutoPlan(crate::automix::AutoPlan),
    /// Stop the Automix transition: playing decks keep their current sound
    /// (the automation is moved into the faders/knobs), armed starts are
    /// cancelled.
    AutoCancel,
    /// Put a sample into a sampler slot (`None` empties it).
    SamplerLoad {
        /// Slot 0..16.
        slot: usize,
        /// Decoded sample at the engine sample rate.
        buffer: Option<Arc<SampleBuffer>>,
    },
    /// Sampler pad pressed.
    SamplerTrigger(usize),
    /// Sampler pad released (gate slots stop).
    SamplerRelease(usize),
    /// Stop one sampler slot.
    SamplerStop(usize),
    /// Stop all sampler slots.
    SamplerStopAll,
    /// Play a sample on the headphones only (`None` stops the preview).
    SamplerPreview(Option<Arc<SampleBuffer>>),
    /// Library preview: play a decoded segment on the headphones only.
    PreviewPlay(Arc<crate::preview::PreviewBuffer>),
    /// Stop the library preview.
    PreviewStop,
    /// Arm a sample recording: source ([`crate::capture::source`]) and
    /// length in beats (0 = until stopped).
    SampleCaptureStart {
        /// Source.
        source: u32,
        /// Beats (0 = free).
        beats: f32,
    },
    /// Stop the sample recording.
    SampleCaptureStop,
    /// Update the beatgrid of the loaded track (analysis finished).
    SetBeatgrid {
        /// Deck index.
        deck: usize,
        /// Track id the grid belongs to (ignored if another track is loaded).
        track_id: u64,
        /// The new beatgrid.
        grid: Arc<analysis::grid::BeatGrid>,
    },
    /// Play/pause toggle.
    TogglePlay(usize),
    /// Start playback.
    Play(usize),
    /// Pause playback.
    Pause(usize),
    /// Cue button pressed (CDJ behaviour).
    CueDown(usize),
    /// Cue button released.
    CueUp(usize),
    /// Jump to a position in seconds.
    Seek {
        /// Deck index.
        deck: usize,
        /// Target position in seconds.
        seconds: f64,
    },
    /// Hot cue pad pressed: jump if set, otherwise store the current position.
    HotCue {
        /// Deck index.
        deck: usize,
        /// Pad 0..8.
        index: usize,
    },
    /// Hot cue pad released (with SLIP: back to the shadow position).
    HotCueUp {
        /// Deck index.
        deck: usize,
        /// Pad 0..8.
        index: usize,
    },
    /// REVERSE on/off: play backwards at the tempo.
    Reverse {
        /// Deck index.
        deck: usize,
        /// Backwards?
        on: bool,
    },
    /// CENSOR held (`on`) / released: backwards, then back to where the
    /// track would be.
    Censor {
        /// Deck index.
        deck: usize,
        /// Held?
        on: bool,
    },
    /// BRAKE (or SPINBACK) to a standstill over the time set in the mixer
    /// parameters.
    Brake {
        /// Deck index.
        deck: usize,
        /// Spinback instead of a brake.
        spinback: bool,
    },
    /// Loop roll held (`on`) / released: a loop of `beats`, afterwards the
    /// deck continues where it would have been.
    LoopRoll {
        /// Deck index.
        deck: usize,
        /// Loop length in beats.
        beats: f64,
        /// Held?
        on: bool,
    },
    /// Cancel an armed start (StartAtBeat) of a deck.
    Disarm(usize),
    /// Delete a hot cue.
    DeleteHotCue {
        /// Deck index.
        deck: usize,
        /// Pad 0..8.
        index: usize,
    },
    /// Toggle an auto loop of `beats` beats.
    AutoLoop {
        /// Deck index.
        deck: usize,
        /// Loop length in beats (1/32 … 32).
        beats: f64,
    },
    /// Set loop in at the current position.
    LoopIn(usize),
    /// Set loop out at the current position and activate the loop.
    LoopOut(usize),
    /// Exit an active loop or re-enable the last loop.
    ReloopExit(usize),
    /// Halve the active loop.
    LoopHalve(usize),
    /// Double the active loop.
    LoopDouble(usize),
    /// Jump by a number of beats (negative = backwards).
    BeatJump {
        /// Deck index.
        deck: usize,
        /// Beats to jump.
        beats: f64,
    },
    /// Choose the sync master (`None` = automatic: the deck started first).
    SetMaster(Option<usize>),
    /// Enable/disable sync lock.
    SetSync {
        /// Deck index.
        deck: usize,
        /// Enable?
        on: bool,
    },
    /// Toggle sync lock.
    ToggleSync(usize),
    /// Attach separated stems to the loaded track (ignored if another
    /// track is loaded meanwhile).
    SetStems {
        /// Deck index.
        deck: usize,
        /// The stems.
        stems: Arc<crate::track::StemBuffers>,
    },
}
