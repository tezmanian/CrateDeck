//! The sandbox: while the audience hears the mix go on unchanged, the DJ
//! tries things out in the headphones – jump, loop, effects, even load
//! another track. Leaving it, everything is as if nothing had happened.
//!
//! The engine core that was playing stays the master and goes on with a
//! frozen copy of the parameters, so the master is bit-identical to a run
//! without sandbox. A second, pre-allocated core is the sandbox: it starts
//! from the same decks (same track buffers, no copies), reads the live
//! parameters, gets all commands and is only heard in the headphones.

use std::sync::Arc;

use crate::dsp::Smoother;
use crate::engine::EngineCore;
use crate::params::Shared;

/// The pre-allocated sandbox of an engine core.
pub struct Sandbox {
    pub(crate) core: EngineCore,
    /// While off: the frozen block. While on: the live block (swapped with
    /// the master core's).
    pub(crate) spare: Arc<Shared>,
    pub(crate) active: bool,
    /// Headphone crossfade 0 (normal cue) .. 1 (sandbox).
    pub(crate) fade: f32,
    pub(crate) cue_mix: Smoother,
    pub(crate) cue_vol: Smoother,
    pub(crate) empty_grid: Arc<analysis::grid::BeatGrid>,
}

impl Sandbox {
    pub(crate) fn new(core: EngineCore, frozen: Arc<Shared>) -> Self {
        let sr = core.sample_rate() as f32;
        Self {
            core,
            spare: frozen,
            active: false,
            fade: 0.0,
            cue_mix: Smoother::new(0.0, 10.0, sr),
            cue_vol: Smoother::new(0.8, 10.0, sr),
            empty_grid: Arc::new(analysis::grid::BeatGrid::default()),
        }
    }
}
