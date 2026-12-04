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
        /// Track tempo (0 = unknown).
        bpm: f64,
        /// First beat in seconds.
        grid_offset: f64,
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
        /// Tempo.
        bpm: f64,
        /// First beat in seconds.
        grid_offset: f64,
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
