//! # core-audio
//!
//! The CrateDeck audio engine. It has no GUI dependencies and can be driven
//! by any front-end.
//!
//! ## Threads and data flow
//!
//! ```text
//!  GUI thread ──┐  Command (rtrb SPSC ring)   ┌──────────────────────────┐
//!  MIDI thread ─┴──────────────────────────▶  │ audio callback           │
//!                                             │  EngineCore::process     │
//!  GUI/MIDI ──── atomics (faders, EQ …) ────▶ │  decks → EQ → filter →   │──▶ device
//!                                             │  FX → faders → master    │
//!  GUI ◀──────── atomics (position, meters) ─ │                          │
//!  GUI ◀──────── old TrackBuffers (rtrb) ──── │                          │
//!  tap ◀──────── master samples (rtrb) ────── └──────────────────────────┘
//!   └─▶ recorder, broadcast (their own queues)
//! ```
//!
//! Tracks are decoded by loader threads (see [`track`]) into RAM and handed
//! to the engine as `Arc<TrackBuffer>`.

pub mod atomic;
pub mod automix;
pub mod capture;
pub mod clock;
pub mod color_fx;
pub mod commands;
pub mod deck;
pub mod dsp;
pub mod engine;
pub mod fx;
pub mod live;
pub mod live_beat;
pub mod output;
pub mod params;
pub mod preview;
pub mod recorder;
pub mod sampler;
pub mod sandbox;
pub mod tap;
pub mod timecode;
pub mod timecode_abs;
pub mod track;

use std::sync::{Arc, Mutex};

pub use commands::Command;
pub use output::{AudioConfig, DeviceInfo};
pub use params::Shared;
pub use recorder::{RecordFormat, Recorder};
pub use track::TrackBuffer;

use engine::EngineCore;
use output::RunningOutput;
use rtrb::{Consumer, Producer, RingBuffer};

/// Number of decks.
pub const NUM_DECKS: usize = 4;
/// Hot cues per deck.
pub const HOT_CUES: usize = 8;
/// Number of effect units.
pub const NUM_FX_UNITS: usize = 2;

/// Queues created together with a new engine core (GUI side).
type PendingQueues = (
    Consumer<track::Garbage>,
    Consumer<f32>,
    Producer<Command>,
    Consumer<f32>,
);

const COMMAND_QUEUE: usize = 1024;
const GARBAGE_QUEUE: usize = 64;
/// Cheap, clonable handle for sending commands from any non-real-time thread
/// (GUI, MIDI). The producer side is guarded by a mutex shared only between
/// those threads – the audio thread never touches it.
#[derive(Clone)]
pub struct Controller {
    /// Shared parameters and status.
    pub shared: Arc<Shared>,
    tx: Arc<Mutex<Producer<Command>>>,
}

impl Controller {
    /// Send a command; returns `false` if the queue was full.
    pub fn send(&self, cmd: Command) -> bool {
        match self.tx.lock() {
            Ok(mut p) => p.push(cmd).is_ok(),
            Err(_) => false,
        }
    }

    /// Send a command that always reaches the real master, also while the
    /// sandbox is on. Marker and command go in together (or not at all).
    pub fn send_master(&self, cmd: Command) -> bool {
        match self.tx.lock() {
            Ok(mut p) => p.slots() >= 2 && p.push(Command::ToMaster).is_ok() && p.push(cmd).is_ok(),
            Err(_) => false,
        }
    }
}

/// Owner of the running audio output, used by the application.
pub struct Engine {
    /// Shared parameters and status.
    pub shared: Arc<Shared>,
    controller: Controller,
    garbage: Option<Consumer<track::Garbage>>,
    sandbox_garbage: Option<Consumer<track::Garbage>>,
    /// Parameters and status the master plays with during the sandbox.
    frozen: Arc<Shared>,
    output: Option<RunningOutput>,
    recorder: Recorder,
    tap: tap::MasterTap,
    /// Error message of the last start attempt.
    pub last_error: Option<String>,
    seen_xruns: u64,
    seen_overloads: u64,
    seen_dropped: u64,
    timecode: Option<output::TimecodeInput>,
    rt_logged: bool,
    capture_rx: Option<Consumer<f32>>,
    input_capture: Option<output::CaptureInput>,
    /// Callback counter at the last check and when it last moved.
    watchdog: (u64, std::time::Instant),
    lost: bool,
}

impl Engine {
    /// Start the engine. When `silent` is set or no device can be opened, a
    /// silent timer-driven output is used so the application stays usable.
    pub fn start(cfg: &AudioConfig, silent: bool) -> Self {
        let shared = Arc::new(Shared::new());
        let frozen = Arc::new(Shared::with_epoch(shared.epoch));
        let (tx, _rx) = RingBuffer::<Command>::new(COMMAND_QUEUE);
        let (_rtx, rrx) = RingBuffer::<f32>::new(4);
        let controller = Controller {
            shared: shared.clone(),
            tx: Arc::new(Mutex::new(tx)),
        };
        let tap = tap::MasterTap::spawn(shared.clone(), rrx);
        let recorder = Recorder::spawn(shared.clone(), tap.handle());
        let mut e = Self {
            shared,
            controller,
            garbage: None,
            sandbox_garbage: None,
            frozen,
            output: None,
            recorder,
            tap,
            last_error: None,
            seen_xruns: 0,
            seen_overloads: 0,
            seen_dropped: 0,
            timecode: None,
            rt_logged: false,
            capture_rx: None,
            input_capture: None,
            watchdog: (0, std::time::Instant::now()),
            lost: false,
        };
        let _ = e.restart(cfg, silent);
        e
    }

    /// (Re)open the output with new settings. Loaded tracks are dropped;
    /// the caller reloads them (sample rate may have changed).
    pub fn restart(&mut self, cfg: &AudioConfig, silent: bool) -> Result<(), String> {
        if self.recorder.is_recording() {
            self.recorder.stop();
        }
        // Stop the old stream first (drops the old core on this thread).
        self.output = None;
        self.shared.master.device_lost.set(false);
        self.lost = false;
        self.watchdog = (
            self.shared.master.callbacks.get(),
            std::time::Instant::now(),
        );
        let mixer = &self.shared.mixer;
        mixer.master_channel.set(cfg.master_channel);
        mixer.cue_channel.set(cfg.cue_channel.unwrap_or(u32::MAX));
        mixer.cue_split.set(cfg.cue_split);

        let shared = self.shared.clone();
        let frozen = self.frozen.clone();
        shared.sandbox_on.set(false);
        let mut pending: Vec<PendingQueues> = Vec::new();
        let mut sb_garbage: Vec<Consumer<track::Garbage>> = Vec::new();
        let mut make_core = |sr: u32| {
            let (tx, rx) = RingBuffer::<Command>::new(COMMAND_QUEUE);
            let (gtx, grx) = RingBuffer::<track::Garbage>::new(GARBAGE_QUEUE);
            let (rtx, rrx) = RingBuffer::<f32>::new(tap::TAP_RING);
            // Sample recordings: 60 s at the engine rate, allocated here.
            let (ctx_, crx) = RingBuffer::<f32>::new(sr as usize * 2 * capture::CAPTURE_SECONDS);
            pending.push((grx, rrx, tx, crx));
            let mut core = EngineCore::new(shared.clone(), sr, rx, gtx, Some(rtx));
            core.set_capture(ctx_);
            // The sandbox is built here, ready for the audio thread.
            let (_, no_commands) = RingBuffer::<Command>::new(1);
            let (sgtx, sgrx) = RingBuffer::<track::Garbage>::new(GARBAGE_QUEUE * 4);
            sb_garbage.push(sgrx);
            let sandbox = EngineCore::new(shared.clone(), sr, no_commands, sgtx, None);
            core.attach_sandbox(sandbox, frozen.clone());
            core
        };
        let result = if silent || cfg.no_device {
            Err("stumm".to_string())
        } else {
            output::start_cpal(cfg, self.shared.clone(), &mut make_core)
        };
        let out = match result {
            Ok(o) => {
                self.last_error = None;
                o
            }
            Err(e) => {
                if !silent {
                    tracing::error!("Audioausgabe konnte nicht gestartet werden: {e}");
                    self.last_error = Some(e);
                }
                let sr = cfg.sample_rate.unwrap_or(48_000);
                let core = make_core(sr);
                output::start_null(
                    sr,
                    cfg.buffer_frames.unwrap_or(256),
                    self.shared.clone(),
                    core,
                )
            }
        };
        // The last created core is the one that is running.
        if let Some((grx, rrx, tx, crx)) = pending.pop() {
            self.garbage = Some(grx);
            self.sandbox_garbage = sb_garbage.pop();
            self.capture_rx = Some(crx);
            self.tap.set_source(rrx);
            if let Ok(mut p) = self.controller.tx.lock() {
                *p = tx;
            }
        }
        self.output = Some(out);
        if self.last_error.is_some() {
            return Err(self.last_error.clone().unwrap_or_default());
        }
        Ok(())
    }

    /// Start, restart or stop the timecode vinyl input.
    pub fn set_timecode(&mut self, cfg: &timecode::TimecodeConfig) -> Result<(), String> {
        self.timecode = None;
        if !cfg.enabled {
            for p in &self.shared.decks {
                p.vinyl_speed.set(0.0);
                p.vinyl_signal.set(0.0);
            }
            return Ok(());
        }
        let input = output::start_timecode(cfg, self.shared.clone(), self.sample_rate())?;
        self.timecode = Some(input);
        Ok(())
    }

    /// Move recorded sample frames (interleaved stereo) into `out`; returns
    /// the sample rate they were recorded at. Call often while recording.
    pub fn drain_capture(&mut self, out: &mut Vec<f32>) -> u32 {
        if let Some(ic) = self.input_capture.as_mut() {
            while let Ok(v) = ic.rx.pop() {
                out.push(v);
            }
            return ic.sample_rate;
        }
        if let Some(rx) = self.capture_rx.as_mut() {
            while let Ok(v) = rx.pop() {
                out.push(v);
            }
        }
        self.sample_rate()
    }

    /// Record a sample from the audio input (not while timecode uses it).
    /// `frames` = exact length at the input rate (`None` = until stopped),
    /// `delay_secs` = wait before recording (quantized start).
    pub fn start_input_capture(
        &mut self,
        cfg: &timecode::TimecodeConfig,
        beats_secs: Option<f64>,
        delay_secs: f64,
    ) -> Result<u32, String> {
        if self.timecode.is_some() {
            return Err("timecode".into());
        }
        let ic = output::start_capture_input(cfg, self.shared.clone(), beats_secs, delay_secs)?;
        let sr = ic.sample_rate;
        self.input_capture = Some(ic);
        Ok(sr)
    }

    /// Stop (and close) the input recording stream.
    pub fn stop_input_capture(&mut self) {
        if self.input_capture.take().is_some() {
            let st = &self.shared.sampler_status;
            if st.rec_state.get() != capture::state::IDLE {
                st.rec_state.set(capture::state::IDLE);
                st.rec_seq.set(st.rec_seq.get().wrapping_add(1));
            }
        }
    }

    /// Is an input recording stream open?
    pub fn input_capture_active(&self) -> bool {
        self.input_capture.is_some()
    }

    /// The running timecode input, if any.
    pub fn timecode_input(&self) -> Option<&output::TimecodeInput> {
        self.timecode.as_ref()
    }

    /// Clonable command sender.
    pub fn controller(&self) -> Controller {
        self.controller.clone()
    }

    /// Send a command.
    pub fn send(&self, cmd: Command) -> bool {
        self.controller.send(cmd)
    }

    /// Send a command to the real master (not the sandbox).
    pub fn send_master(&self, cmd: Command) -> bool {
        self.controller.send_master(cmd)
    }

    /// Running sample rate.
    pub fn sample_rate(&self) -> u32 {
        self.output
            .as_ref()
            .map(|o| o.sample_rate)
            .unwrap_or(48_000)
    }

    /// Info about the running output.
    pub fn output(&self) -> Option<&RunningOutput> {
        self.output.as_ref()
    }

    /// Switch the sandbox on or off: the master plays on from the current
    /// state, controls and commands only reach the headphones.
    pub fn set_sandbox(&self, on: bool) -> bool {
        self.send(Command::Sandbox(on))
    }

    /// The block the real master plays with (during the sandbox: the frozen
    /// copy). Automix reads positions and controls here.
    pub fn master_shared(&self) -> Arc<Shared> {
        if self.shared.sandbox_on.get() {
            self.frozen.clone()
        } else {
            self.shared.clone()
        }
    }

    /// What the audience hears (during the sandbox: the master decks).
    pub fn master_view(&self) -> &Shared {
        if self.shared.sandbox_on.get() {
            &self.frozen
        } else {
            &self.shared
        }
    }

    /// The master tap (subscribe for the master signal).
    pub fn tap(&self) -> tap::TapHandle {
        self.tap.handle()
    }

    /// The recorder.
    pub fn recorder(&self) -> &Recorder {
        &self.recorder
    }

    /// The output device is gone (the driver said so, or the callbacks
    /// stopped for more than two seconds). The application keeps running;
    /// [`Engine::restart`] connects again.
    pub fn device_lost(&self) -> bool {
        self.lost
    }

    fn check_device(&mut self) {
        if self.lost {
            return;
        }
        let is_device = self.output.as_ref().is_some_and(|o| !o.is_null());
        let n = self.shared.master.callbacks.get();
        if n != self.watchdog.0 {
            self.watchdog = (n, std::time::Instant::now());
        }
        let stalled = is_device && self.watchdog.1.elapsed() > std::time::Duration::from_secs(2);
        if self.shared.master.device_lost.get() || stalled {
            self.lost = true;
            tracing::error!(
                "Audiogerät nicht mehr verfügbar ({})",
                if stalled {
                    "keine Callbacks mehr"
                } else {
                    "vom Treiber gemeldet"
                }
            );
        }
    }

    /// Call regularly from the GUI thread: frees returned track buffers and
    /// logs glitches detected by the audio thread.
    pub fn maintenance(&mut self) {
        self.check_device();
        if !self.rt_logged && self.shared.master.rt_priority.get() {
            self.rt_logged = true;
            tracing::info!("Audio-Thread läuft mit Echtzeit-Priorität");
        }
        if let Some(g) = self.garbage.as_mut() {
            let mut old = Vec::new();
            while let Ok(t) = g.pop() {
                old.push(t);
            }
            if let Some(s) = self.sandbox_garbage.as_mut() {
                while let Ok(t) = s.pop() {
                    old.push(t);
                }
            }
            if !old.is_empty() {
                // Freeing a decoded track (tens of MB) can take several ms;
                // do it off the GUI thread so the display never hitches.
                let _ = std::thread::Builder::new()
                    .name("cratedeck-free".into())
                    .spawn(move || drop(old));
            }
        }
        let m = &self.shared.master;
        let x = m.xruns.get();
        if x != self.seen_xruns {
            tracing::warn!(
                "Audio-Aussetzer erkannt: {} neu (gesamt {x}). Puffergröße erhöhen?",
                x - self.seen_xruns
            );
            self.seen_xruns = x;
        }
        let o = m.overloads.get();
        if o != self.seen_overloads {
            tracing::warn!(
                "Audio-Callback überlastet: {} neu (gesamt {o}, Spitzenlast {:.0} %)",
                o - self.seen_overloads,
                m.load_peak.take() * 100.0
            );
            self.seen_overloads = o;
        }
        let d = m.rec_dropped.get();
        if d != self.seen_dropped {
            tracing::warn!(
                "Aufnahme: {} Samples verworfen (Festplatte zu langsam?)",
                d - self.seen_dropped
            );
            self.seen_dropped = d;
        }
    }
}

/// Track id of the placeholder "track" a live deck holds (so the deck counts
/// as loaded, playing and able to lead the sync).
pub const LIVE_TRACK_ID: u64 = u64::MAX - 7;
