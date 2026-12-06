//! The application: owns the engine, the library and all GUI state, and
//! glues workers, keyboard, MIDI and the views together.

use crate::i18n::tr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_audio::{Command, Engine, TrackBuffer, HOT_CUES, NUM_DECKS};
use crossbeam_channel::{Receiver, Sender};
use eframe::egui::{self, Key};
use library::{Library, ListKind, SortColumn, Source, Track, TrackId};

use crate::config::{self, AppConfig};
use crate::control::{ControlState, Ctl};
use crate::shortcuts::{Action, DeckAction, KeyCombo};
use crate::ui;
use crate::workers::{self, Analyzer, LoadRequest, LoadedTrack, WorkerMsg};

/// Per-deck GUI state.
#[derive(Default)]
pub struct DeckUi {
    /// Track on the deck.
    pub loaded: Option<LoadedTrack>,
    /// Title of a track being decoded.
    pub loading: Option<String>,
    pub(crate) gen: u64,
    pub(crate) saved_cues: Option<(f64, [f64; HOT_CUES])>,
    pub(crate) play_secs: f64,
    pub(crate) recorded: bool,
    /// Smoothed meter values (L/R).
    pub meter: [f32; 2],
    /// Cue button held with the mouse.
    pub cue_mouse: bool,
    /// Bend buttons held with the mouse (down, up).
    pub bend_mouse: [bool; 2],
    /// Smoothed play position for display (seconds).
    pub disp_pos: f64,
    /// Stem separation progress (0..1) while running.
    pub stem_progress: Option<f32>,
    /// Where the current stems came from ("DSP, live", "… gespeichert").
    pub stem_source: Option<String>,
    /// Auto-Gain applied to this deck: (dB, track loudness in LUFS).
    pub auto_gain: Option<(f64, f64)>,
    /// Selected mode of the 2×4 pad grid.
    pub pad_mode: crate::ui::deck::PadMode,
    /// Smoothed stem meters (vocals, drums, bass, melody).
    pub stem_meter: [f32; 4],
    /// Cancels the running stem separation of this deck.
    pub stem_cancel: Arc<std::sync::atomic::AtomicBool>,
    /// Phase-locked display clock of this deck.
    pub playhead: crate::playhead::Playhead,
    /// Tap-tempo measurement.
    pub tap: analysis::grid::TapTempo,
    /// Text of the BPM input field while it is open.
    pub bpm_edit: Option<String>,
    /// Text of the target-BPM input (double-click on the BPM).
    pub tempo_edit: Option<String>,
    /// Target BPM that needs a larger pitch range: (target, range).
    pub range_prompt: Option<(f64, f32)>,
    /// Stem volumes before a preset pad (Acapella, Instr., Drums) was pressed.
    pub stem_preset_undo: Option<[f32; 4]>,
    /// Stem channels show the filter knobs instead of the volume bars.
    pub stem_view_filter: bool,
    /// The mouse holds the big waveform (scratch).
    pub scratch_mouse: bool,
    /// Momentary pads held with the mouse (hot cues with slip, rolls, censor).
    pub pad_held: [bool; 8],
    /// Length of the loop roll held with the mouse (beats).
    pub roll_beats: f64,
    /// The last brake pad pressed was SPINBACK.
    pub last_brake_back: bool,
}

/// Library browser state.
/// Inputs that define the current browser view (source, query, sort,
/// direction, filters, deck-A key).
type ViewKey = (
    Source,
    String,
    SortColumn,
    bool,
    bool,
    bool,
    Option<String>,
    (bool, bool, u64),
);

/// Library browser state.
pub struct BrowserState {
    /// Shown source.
    pub source: Source,
    /// Search text.
    pub query: String,
    /// Sort column.
    pub sort: SortColumn,
    /// Ascending?
    pub ascending: bool,
    /// Current result.
    pub view: Vec<TrackId>,
    view_key: Option<ViewKey>,
    view_rev: u64,
    last_refresh: Option<Instant>,
    /// Selected track.
    pub selected: Option<TrackId>,
    /// Scroll the table to the selection.
    pub scroll_to_selected: bool,
    /// Request keyboard focus for the search field.
    pub focus_search: bool,
    /// List being renamed.
    pub renaming: Option<(u64, String)>,
    /// Show only tracks harmonically compatible with deck A.
    pub filter_compat: bool,
    /// Reference deck of that filter (`None` = sync master, else deck A).
    pub compat_deck: Option<usize>,
    /// Show only tracks with pre-computed stems.
    pub filter_stems: bool,
    /// Show only tracks whose file is missing.
    pub filter_missing: bool,
    /// Hide tracks on drives that are not connected.
    pub filter_online: bool,
    /// Selected tracks (`selected` is the focused one of them).
    pub selection: crate::selection::Selection,
    /// Problems in the search text (unknown field, bad value).
    pub search_warnings: Vec<String>,
    /// Tracks to remove from the library (confirmation shown).
    pub confirm_remove: Option<Vec<TrackId>>,
    /// Header column being dragged (index in the shown columns).
    pub drag_col: Option<usize>,
    /// Search for moved files running in the background.
    pub relink: Option<crossbeam_channel::Receiver<Vec<(TrackId, PathBuf)>>>,
    /// Folder view includes sub folders.
    pub folder_recursive: bool,
    /// Suggestions panel shown.
    pub show_suggest: bool,
    /// Suggestions and what they were made for.
    pub suggest_cache: Option<(
        crate::ui::suggest::SuggestKey,
        Vec<crate::mcp_tools::Suggestion>,
    )>,
}

impl Default for BrowserState {
    fn default() -> Self {
        Self {
            source: Source::Collection,
            query: String::new(),
            sort: SortColumn::Artist,
            ascending: true,
            view: Vec::new(),
            view_key: None,
            view_rev: 0,
            last_refresh: None,
            selected: None,
            scroll_to_selected: false,
            focus_search: false,
            renaming: None,
            filter_compat: false,
            compat_deck: None,
            filter_stems: false,
            filter_missing: false,
            filter_online: false,
            selection: Default::default(),
            search_warnings: Vec::new(),
            confirm_remove: None,
            drag_col: None,
            relink: None,
            folder_recursive: true,
            show_suggest: false,
            suggest_cache: None,
        }
    }
}

/// Settings window state.
#[derive(Default)]
pub struct SettingsState {
    /// Window open?
    pub open: bool,
    /// Selected tab.
    pub page: crate::ui::settings::Page,
    /// Search text in the settings sidebar.
    pub search: String,
    /// Section of the Streaming tab to scroll to (set by a click elsewhere).
    pub focus: Option<&'static str>,
    /// Pending audio settings (applied with a button).
    pub audio: Option<core_audio::AudioConfig>,
    /// Cached device list for the selected host.
    pub devices: Vec<core_audio::DeviceInfo>,
    /// Host the device list belongs to.
    pub devices_host: Option<Option<String>>,
    /// Action waiting for a key press.
    pub capture: Option<String>,
    /// Cached MIDI port list.
    pub midi_ports: Vec<String>,
    /// Cached timecode input devices.
    pub tc_devices: Vec<core_audio::DeviceInfo>,
    /// Host the timecode device list belongs to.
    pub tc_host: Option<Option<String>>,
}

/// MIDI connection and mapping.
pub struct MidiState {
    /// Open input.
    pub conn: Option<midi::InputConnection>,
    /// Active mapping (shared with the MIDI thread).
    pub mapping: Arc<Mutex<midi::Mapping>>,
    /// Target waiting for MIDI learn.
    pub learn: Arc<Mutex<Option<(String, midi::ControlMode)>>>,
    /// Last received control (for display).
    pub last: Arc<Mutex<Option<String>>>,
    pub ui_tx: Sender<MidiUi>,
    /// Output to the controller (LED feedback), if the device has one.
    pub out: Option<midi::OutputConnection>,
    ui_rx: Receiver<MidiUi>,
    /// Bumped when the mapping changes (the MIDI thread prepares it anew).
    pub generation: Arc<std::sync::atomic::AtomicU64>,
    /// Recent incoming messages (Settings → MIDI → Monitor).
    pub monitor: Arc<Mutex<midi::monitor::Monitor>>,
    /// Shift held per side (for LEDs with a Shift variant).
    pub shifted: Arc<[core_audio::atomic::Flag; 2]>,
    /// Time base of the monitor and the LED blink phase.
    pub started: Instant,
    /// LED feedback.
    pub leds: crate::controller::LedRuntime,
    /// Port lists from the background poll.
    pub ports_rx: Option<Receiver<crate::controller::Ports>>,
    /// Latest port lists.
    pub ports: crate::controller::Ports,
    /// Where the active mapping comes from.
    pub origin: crate::controller::Origin,
    /// Port that failed to open (not retried until it disappears).
    pub failed: Option<String>,
    /// Audio setup the connected controller suggests (asked once).
    pub audio_offer: Option<midi::AudioHint>,
    /// Guided learning: messages go here instead of to the mapping.
    pub guide_events: Arc<Mutex<Option<Sender<midi::MidiEvent>>>>,
    /// Running guided learning.
    pub guide: Option<crate::ui::midi_ui::GuideUi>,
    /// Monitor window open.
    pub monitor_open: bool,
    /// Mixxx import and export.
    pub mixxx: crate::ui::mixxx_ui::MixxxState,
    /// Script thread of the active Mixxx mapping.
    pub script: Option<mixxx_script::bridge::Handle>,
    /// Messages of the script to the controller.
    pub script_rx: Option<Receiver<Vec<u8>>>,
    /// Why the script was stopped (shown in the settings).
    pub script_error: Option<String>,
    /// Base lighting the start messages were sent for.
    pub light_sent: midi::raw::BaseLight,
    /// Keep-alive message and its interval (from the mapping).
    pub keep_alive: Option<(Vec<u8>, Duration)>,
    /// When the last keep-alive was sent.
    pub keep_alive_at: Instant,
}

/// Messages from the MIDI thread to the GUI.
pub enum MidiUi {
    /// Perform a GUI action.
    Action(Action),
    /// A control was learned.
    Learned(String, midi::MidiKey),
    /// A performance pad (as the deck's pad mode says).
    Pad {
        /// Deck.
        deck: usize,
        /// Pad 0..8.
        pad: usize,
        /// Pressed or released.
        pressed: bool,
        /// Shift held.
        shift: bool,
    },
    /// Switch a deck's pad mode.
    PadMode {
        /// Deck.
        deck: usize,
        /// Mode.
        mode: crate::ui::deck::PadMode,
    },
    /// Library browse encoder: steps (negative = up).
    Browse(i32),
}

struct Screenshot {
    path: PathBuf,
    frames: u32,
    requested: bool,
    started: Instant,
    requested_at: u32,
}

/// The CrateDeck application.
pub struct CrateDeckApp {
    /// Settings.
    pub cfg: AppConfig,
    /// Audio engine.
    pub engine: Engine,
    /// Control layer.
    pub ctl: Ctl,
    /// Music library.
    pub library: Library,
    /// Worker channel (sender).
    pub tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
    /// Background analysis.
    pub analyzer: Analyzer,
    /// Deck GUI state.
    pub decks: [DeckUi; NUM_DECKS],
    /// Library browser.
    pub browser: BrowserState,
    /// Settings window.
    pub settings: SettingsState,
    /// MIDI.
    pub midi: MidiState,
    watcher: Option<notify::RecommendedWatcher>,
    /// Status line message.
    pub status: Option<(String, Instant, bool)>,
    /// Folder import progress.
    pub import_progress: Option<(usize, usize)>,
    /// Smoothed master meter.
    pub master_meter: [f32; 2],
    /// Level of each deck as the real master has it (the screen's meters
    /// show the sandbox while it is on); used for "which track is heard".
    pub master_deck_meter: [[f32; 2]; NUM_DECKS],
    /// Smoothed sampler channel meter.
    pub sampler_meter: f32,
    /// Smoothed headphone meter.
    pub cue_meter: f32,
    screenshot: Option<Screenshot>,
    keymap: Vec<(KeyCombo, Action)>,
    held: std::collections::HashMap<Key, Action>,
    last_frame: Instant,
    frame_clock: crate::playhead::FrameClock,
    /// (frame interval, update cost) samples, recorded in screenshot mode.
    frame_stats: Vec<(f64, f64)>,
    /// Running in demo/screenshot mode (no persistence).
    pub demo_mode: bool,
    /// Hot cue colours per deck (from the library).
    pub hot_colors: [[egui::Color32; HOT_CUES]; NUM_DECKS],
    /// Is the about window open?
    pub about_open: bool,
    /// Running MCP server.
    pub mcp: Option<crate::mcp::McpServer>,
    mcp_rx: Option<crossbeam_channel::Receiver<crate::mcp::ToolCall>>,
    /// Last MCP start error.
    pub mcp_error: Option<String>,
    /// Last timecode input error.
    pub timecode_error: Option<String>,
    /// Running model downloads.
    pub model_downloads:
        std::collections::HashMap<&'static str, Arc<crate::ai_stems::DownloadState>>,
    /// Background stem pre-computation.
    pub stem_batch: workers::StemBatch,
    /// UI context (repaint requests from app logic).
    pub egui_ctx: egui::Context,
    /// Sampler bank and pad state.
    pub sampler: crate::sampler::SamplerUi,
    /// Sample folders and list.
    pub samples: crate::samples::SamplesUi,
    /// Sample recorder.
    pub capture: crate::sample_rec::CaptureUi,
    /// Automix queue and state.
    pub automix: crate::automix::Automix,
    /// The loss of the audio device was already announced.
    pub audio_lost_reported: bool,
    /// The last run crashed: notice with the log path (closed by the user).
    pub crash_notice: Option<crate::crash::CrashNotice>,
    /// Running Mix Point Link.
    pub mix_link: Option<crate::mix_link::MixLink>,
    /// Library opening, backups, export.
    pub lib_io: crate::library_io::LibraryIo,
    /// Cover pictures.
    pub covers: crate::covers::Covers,
    /// Which track files exist.
    pub files: crate::file_state::FileState,
    /// External drives: connected or not, moved, paused jobs.
    pub drives: crate::drives::Drives,
    /// Library preview player (headphones only).
    pub preview: crate::preview_player::PreviewPlayer,
    /// UPnP / DLNA / Sonos speakers.
    pub upnp: crate::upnp_app::UpnpState,
    /// Sandbox (headphones only).
    pub sandbox: crate::sandbox_app::SandboxState,
    /// MIDI Clock out: the running sender and the settings it runs with.
    pub clock: Option<(
        crate::midi_clock::ClockSender,
        crate::midi_clock::ClockConfig,
    )>,
    /// Ableton Link adapter (None if this build has no Link).
    #[cfg(has_link)]
    pub link: Option<crate::link::sync::LinkSync>,
    /// Beat tracker thread for live decks.
    #[allow(dead_code)] // kept alive for its Drop (stops the thread)
    pub live_beat: Option<crate::live_input::LiveBeatThread>,
    /// HID controllers (device search, mappings, recordings).
    pub hid: Option<crate::hid_app::HidManager>,
    /// Decks whose saved timecode mode waits for a signal.
    pub tc_waiting: [bool; core_audio::NUM_DECKS],
    /// Decks already switched to live by their saved setting.
    pub live_auto: [bool; core_audio::NUM_DECKS],
    /// Live broadcast (ON AIR).
    pub broadcast: crate::broadcast_app::BroadcastState,
    /// Tracks whose vocal regions are being found.
    pub vocals_jobs: std::collections::HashSet<TrackId>,
    /// Tracks with stems but unknown vocals were queued once.
    pub vocals_scanned: bool,
    /// Open tag editor.
    pub tag_editor: Option<crate::tag_editor::TagEditor>,
    /// Smart playlist editor, import mode, duplicates.
    pub lib_windows: crate::library_windows::LibraryWindows,
}

impl CrateDeckApp {
    /// Create the app. `screenshot` switches to a deterministic demo setup.
    pub fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<PathBuf>) -> Self {
        let demo_mode = screenshot.is_some();
        let cfg = if demo_mode {
            AppConfig::default()
        } else {
            AppConfig::load()
        };
        crate::i18n::apply(cfg.language);
        ui::theme::apply(&cc.egui_ctx);
        cc.egui_ctx.set_zoom_factor(cfg.ui_zoom.clamp(0.6, 2.0));
        let engine = Engine::start(&cfg.audio, demo_mode);
        let live_beat = crate::live_input::LiveBeatThread::start(engine.controller());
        let ctl = Ctl {
            engine: engine.controller(),
            state: Arc::new(ControlState::default()),
        };
        let (tx, rx) = workers::channel();
        let stem_batch = workers::StemBatch::new(tx.clone(), cc.egui_ctx.clone());
        let mut status = None;
        let lib_path = crate::library_io::library_path();
        let mut opening = None;
        let library = if demo_mode {
            Library::in_memory()
        } else if Library::needs_takeover(&lib_path) {
            // First start after the switch to SQLite: take the old library
            // over in the background, with a progress window if it takes long.
            opening = Some(crate::library_io::LibraryOpening::start(
                lib_path,
                cc.egui_ctx.clone(),
            ));
            Library::in_memory()
        } else {
            match Library::open(&lib_path) {
                Ok(mut l) => {
                    crate::migrate::fix_library(&mut l);
                    l
                }
                Err(e) => {
                    tracing::error!("Bibliothek konnte nicht geöffnet werden: {e}");
                    status = Some((
                        tf!(
                            "Bibliothek nicht verfügbar: {e}",
                            "Library not available: {e}"
                        ),
                        Instant::now(),
                        true,
                    ));
                    Library::in_memory()
                }
            }
        };
        let (ui_tx, ui_rx) = crossbeam_channel::unbounded();
        let mapping = if demo_mode {
            midi::Mapping::generic_two_deck()
        } else {
            midi::Mapping::load(&config::config_dir().join("midi").join("mapping.toml"))
                .unwrap_or_else(|_| midi::Mapping::generic_two_deck())
        };
        let mut app = Self {
            analyzer: Analyzer::new(tx.clone()),
            cfg,
            engine,
            ctl,
            library,
            tx,
            rx,
            decks: Default::default(),
            browser: BrowserState::default(),
            settings: SettingsState::default(),
            midi: MidiState {
                conn: None,
                mapping: Arc::new(Mutex::new(mapping)),
                learn: Arc::new(Mutex::new(None)),
                last: Arc::new(Mutex::new(None)),
                ui_tx,
                out: None,
                ui_rx,
                generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                monitor: Arc::new(Mutex::new(midi::monitor::Monitor::default())),
                shifted: Arc::new([
                    core_audio::atomic::Flag::new(false),
                    core_audio::atomic::Flag::new(false),
                ]),
                started: Instant::now(),
                leds: Default::default(),
                ports_rx: None,
                ports: Default::default(),
                origin: Default::default(),
                failed: None,
                audio_offer: None,
                guide_events: Arc::new(Mutex::new(None)),
                guide: None,
                monitor_open: false,
                mixxx: Default::default(),
                script: None,
                script_rx: None,
                script_error: None,
                light_sent: Default::default(),
                keep_alive: None,
                keep_alive_at: Instant::now(),
            },
            watcher: None,
            status,
            import_progress: None,
            master_meter: [0.0; 2],
            master_deck_meter: [[0.0; 2]; NUM_DECKS],
            sampler_meter: 0.0,
            cue_meter: 0.0,
            screenshot: screenshot.map(|path| Screenshot {
                path,
                frames: 0,
                requested: false,
                started: Instant::now(),
                requested_at: 0,
            }),
            keymap: Vec::new(),
            held: Default::default(),
            last_frame: Instant::now(),
            frame_clock: Default::default(),
            frame_stats: Vec::new(),
            demo_mode,
            hot_colors: [library::HOT_CUE_COLORS.map(ui::theme::rgb); NUM_DECKS],
            about_open: false,
            mcp: None,
            mcp_rx: None,
            mcp_error: None,
            timecode_error: None,
            stem_batch,
            egui_ctx: cc.egui_ctx.clone(),
            sampler: crate::sampler::SamplerUi::new(crate::sampler::Bank::default()),
            samples: Default::default(),
            capture: crate::sample_rec::CaptureUi {
                beats: 4.0,
                ..Default::default()
            },
            model_downloads: Default::default(),
            automix: Default::default(),
            mix_link: None,
            covers: crate::covers::Covers::new(cc.egui_ctx.clone()),
            files: crate::file_state::FileState::new(cc.egui_ctx.clone()),
            preview: Default::default(),
            upnp: Default::default(),
            sandbox: Default::default(),
            clock: None,
            #[cfg(has_link)]
            link: None,
            live_beat: Some(live_beat),
            hid: None,
            tc_waiting: [false; core_audio::NUM_DECKS],
            live_auto: [false; core_audio::NUM_DECKS],
            broadcast: Default::default(),
            vocals_jobs: Default::default(),
            vocals_scanned: false,
            drives: {
                let c = cc.egui_ctx.clone();
                crate::drives::Drives::start(Duration::from_secs(3), move || c.request_repaint())
            },
            tag_editor: None,
            lib_windows: Default::default(),
            lib_io: crate::library_io::LibraryIo {
                opening,
                export_json: true,
                ..Default::default()
            },
            audio_lost_reported: false,
            crash_notice: if demo_mode {
                None
            } else {
                crate::crash::notice()
            },
        };
        app.apply_mixer_settings();
        app.automix_apply_settings();
        app.automix.queue = app.library.setting("automix_queue").unwrap_or_default();
        if !demo_mode && app.lib_io.opening.is_none() {
            app.after_library_open();
        }
        app.rebuild_keymap();
        if let Some(e) = app.engine.last_error.clone() {
            app.set_status(
                tf!(
                    "Audioausgabe nicht verfügbar ({e}) – Einstellungen prüfen",
                    "Audio output not available ({e}) – check the settings"
                ),
                true,
            );
        }
        if demo_mode {
            app.setup_demo(&cc.egui_ctx);
            app.restart_mcp(&cc.egui_ctx);
            if !app.demo_mode {
                app.restart_timecode();
            }
        } else {
            // Controllers are found by the port poll (also after plugging in).
            app.midi.ports_rx = Some(crate::controller::spawn_port_poll(cc.egui_ctx.clone()));
            app.restart_watcher(&cc.egui_ctx);
            app.restart_mcp(&cc.egui_ctx);
            if !app.demo_mode {
                app.restart_timecode();
            }
            app.queue_unanalyzed(&cc.egui_ctx);
            // Last used sampler bank (files are referenced, loaded in the background).
            let name = app.cfg.sampler_bank.clone();
            if let Ok(bank) = crate::sampler::Bank::load_from(&crate::sampler::Bank::dir(), &name) {
                app.sampler = crate::sampler::SamplerUi::new(bank);
                app.sampler_reload_all(&cc.egui_ctx);
            }
            app.samples.index = crate::samples::SampleIndex::load();
            app.samples_restart();
        }
        // QA: CRATEDECK_PANIC_TEST=1 crashes on purpose (checks the crash notice).
        if std::env::var_os("CRATEDECK_PANIC_TEST").is_some() && !demo_mode {
            panic!("CRATEDECK_PANIC_TEST: absichtlicher Absturz zum Testen");
        }
        if !demo_mode {
            let egui_ctx = cc.egui_ctx.clone();
            app.hid = Some(crate::hid_app::HidManager::start(
                app.ctl.clone(),
                app.midi.ui_tx.clone(),
                app.cfg.hid.clone(),
                move || egui_ctx.request_repaint(),
            ));
        }
        app
    }

    fn apply_mixer_settings(&self) {
        let sh = &self.engine.shared;
        sh.mixer.quantize.set(self.cfg.quantize);
        sh.mixer.keylock_hq.set(self.cfg.keylock_hq);
        sh.mixer.xfader_curve.set(self.cfg.crossfader_curve);
        self.apply_mixer_settings_brake();
        sh.mixer
            .eq_model
            .set(core_audio::dsp::EqModel::from_id(&self.cfg.eq_model).unwrap_or_default() as u32);
        sh.mixer.channel_fx.set(
            core_audio::color_fx::ChannelFx::from_id(&self.cfg.channel_fx).unwrap_or_default()
                as u32,
        );
        for deck in &sh.decks {
            deck.pitch_range.set(self.cfg.pitch_range);
            deck.keylock.set(self.cfg.keylock_default);
        }
    }

    /// Choose the EQ model of all channels (saved; switches without a click).
    pub fn set_eq_model(&mut self, m: core_audio::dsp::EqModel) {
        self.engine.shared.mixer.eq_model.set(m as u32);
        self.cfg.eq_model = m.id().to_string();
        if !self.demo_mode {
            self.cfg.save();
        }
    }

    /// Choose the channel effect of all channel knobs (saved).
    pub fn set_channel_fx(&mut self, kind: core_audio::color_fx::ChannelFx) {
        self.engine.shared.mixer.channel_fx.set(kind as u32);
        self.cfg.channel_fx = kind.id().to_string();
        if !self.demo_mode {
            self.cfg.save();
        }
    }

    /// Set the BRAKE / SPINBACK length (saved).
    pub fn set_brake_len(&mut self, len: f32, in_beats: bool) {
        self.cfg.brake_len = len;
        self.cfg.brake_in_beats = in_beats;
        self.apply_mixer_settings_brake();
        if !self.demo_mode {
            self.cfg.save();
        }
    }

    fn apply_mixer_settings_brake(&self) {
        let m = &self.engine.shared.mixer;
        m.brake_len.set(self.cfg.brake_len);
        m.brake_in_beats.set(self.cfg.brake_in_beats);
    }

    /// Rebuild the key → action table from the settings.
    pub fn rebuild_keymap(&mut self) {
        self.keymap = self
            .cfg
            .shortcuts
            .iter()
            .filter_map(|(id, k)| Some((KeyCombo::parse(k)?, Action::from_id(id)?)))
            .collect();
    }

    /// Show a status message.
    pub fn set_status(&mut self, msg: impl Into<String>, error: bool) {
        let m = msg.into();
        if error {
            tracing::warn!("{m}");
        } else {
            tracing::info!("{m}");
        }
        self.status = Some((m, Instant::now(), error));
    }

    pub(crate) fn bpm_options(&self) -> analysis::BpmOptions {
        analysis::BpmOptions {
            min_bpm: self.cfg.bpm_min,
            ..Default::default()
        }
    }

    /// Queue analysis for all tracks that were never analysed.
    pub fn queue_unanalyzed(&mut self, ctx: &egui::Context) {
        let opts = self.bpm_options();
        let todo: Vec<(TrackId, PathBuf)> = self
            .library
            .tracks()
            .iter()
            .filter(|t| !t.analyzed)
            .map(|t| (t.id, t.path.clone()))
            .collect();
        for (id, p) in todo {
            self.analyzer.queue(id, p, opts, ctx);
        }
    }

    /// Re-analyse the whole collection.
    pub fn reanalyze_all(&mut self, ctx: &egui::Context) {
        let opts = self.bpm_options();
        let all: Vec<(TrackId, PathBuf)> = self
            .library
            .tracks()
            .iter()
            .map(|t| (t.id, t.path.clone()))
            .collect();
        for (id, p) in all {
            self.analyzer.queue(id, p, opts, ctx);
        }
        // Their tracks are analysed too (key, loudness), the grid stays.
        let kept = self
            .library
            .tracks()
            .iter()
            .filter(|t| !t.grid_follows_analysis())
            .count();
        if kept > 0 {
            self.set_status(
                tf!(
                    "Neu-Analyse: {kept} gesperrte oder manuelle Raster bleiben unverändert",
                    "Re-analysis: {kept} locked or manual grids stay unchanged"
                ),
                false,
            );
        }
    }

    /// (Re)start the folder watcher.
    pub fn restart_watcher(&mut self, ctx: &egui::Context) {
        self.watcher = None;
        if self.cfg.watch_folders && !self.library.folders.is_empty() {
            self.watcher =
                workers::watch_folders(&self.library.folders, self.tx.clone(), ctx.clone());
        }
    }

    // ----- loading ----------------------------------------------------------

    /// Load a library track onto a deck.
    pub fn load_track(&mut self, deck: usize, id: TrackId, ctx: &egui::Context) {
        if deck >= NUM_DECKS || deck >= self.cfg.decks() {
            return;
        }
        // Four decks: show the deck that gets the track on its side.
        if self.cfg.decks() == 4 {
            self.ctl.state.layer[deck % 2].set(deck >= 2);
        }
        if self.engine.shared.deck_status[deck].playing.get() {
            self.set_status(
                tf!(
                    "Deck {} spielt gerade – erst stoppen, dann laden",
                    "Deck {} is playing – stop it before loading",
                    crate::shortcuts::deck_letter(deck)
                ),
                true,
            );
            return;
        }
        let Some(track) = self.library.get(id).cloned() else {
            return;
        };
        if crate::drives::is_offline(&track.path) {
            let name = self
                .library
                .drive_label_of(&track.path)
                .unwrap_or_else(|| track.path.display().to_string());
            self.set_status(
                tf!(
                    "Laufwerk ‚{name}‘ ist nicht verbunden",
                    "Drive ‘{name}’ is not connected"
                ),
                true,
            );
            return;
        }
        if !track.path.is_file() {
            self.set_status(
                tf!(
                    "Datei nicht gefunden: {}",
                    "File not found: {}",
                    track.path.display()
                ),
                true,
            );
            return;
        }
        let d = &mut self.decks[deck];
        d.gen += 1;
        d.loading = Some(track.display_name());
        // A running stem separation for the previous track is cancelled.
        d.stem_cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        d.stem_cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        d.stem_progress = None;
        d.stem_source = None;
        let stems = self.cfg.auto_stems.then(|| d.stem_cancel.clone());
        self.hot_colors[deck] = std::array::from_fn(|i| {
            ui::theme::rgb(
                track.hot_cues[i]
                    .as_ref()
                    .map(|h| h.color)
                    .unwrap_or(library::HOT_CUE_COLORS[i]),
            )
        });
        workers::spawn_load(
            LoadRequest {
                deck,
                gen: d.gen,
                analyze: !track.analyzed,
                track,
                sample_rate: self.engine.sample_rate(),
                bpm: self.bpm_options(),
                stems,
                save_stems: self.cfg.save_stems,
                ai_model: self.stem_model().filter(|_| self.cfg.stem_model_live),
            },
            self.tx.clone(),
            ctx.clone(),
        );
    }

    /// Load a file from disk (drag & drop from the file manager).
    pub fn load_file(&mut self, deck: usize, path: &std::path::Path, ctx: &egui::Context) {
        match self.library.add_file(path) {
            Ok(id) => {
                self.load_track(deck, id, ctx);
                self.browser.view_key = None;
            }
            Err(e) => self.set_status(
                tf!(
                    "Datei konnte nicht übernommen werden: {e}",
                    "File could not be added: {e}"
                ),
                true,
            ),
        }
    }

    fn send_load(&mut self, deck: usize, info: &LoadedTrack, start_at: Option<f64>, play: bool) {
        let t = self.library.get(info.id);
        let cue = t.map(|t| t.cue_point).unwrap_or(info.grid_offset);
        let hot = t.map(|t| t.hot_cue_positions()).unwrap_or([None; HOT_CUES]);
        self.engine.send(Command::Load {
            deck,
            track: info.buffer.clone(),
            grid: info.grid.clone(),
            cue_point: cue,
            hot_cues: hot,
            start_at: start_at.unwrap_or(cue),
            play,
        });
        let st = &self.engine.shared.deck_status[deck];
        st.track_id.set(info.id);
        let d = &mut self.decks[deck];
        d.saved_cues = Some((cue, hot.map(|h| h.unwrap_or(-1.0))));
    }

    /// Beatgrid in all waveforms on/off (saved).
    pub fn toggle_grid(&mut self) {
        self.cfg.show_grid = !self.cfg.show_grid;
        if !self.demo_mode {
            self.cfg.save();
        }
    }

    /// Playback rate of deck `d` for drawing the waveforms in real time:
    /// tempo (pitch fader or SYNC) plus pitch bend; also while paused, so
    /// the zoom does not jump. Timecode decks use the record speed.
    pub fn display_rate(&self, d: usize) -> f64 {
        let sh = &self.engine.shared;
        let p = &sh.decks[d];
        let tempo = sh.deck_status[d].tempo.get();
        if p.vinyl.get() {
            tempo.abs()
        } else {
            (tempo + p.bend.get() as f64).abs()
        }
    }

    /// Open the audio output again (after the device was unplugged). Loaded
    /// tracks stay and keep their positions; playback does not restart by
    /// itself.
    pub fn reconnect_audio(&mut self, ctx: &egui::Context) {
        let pos: Vec<f64> = (0..NUM_DECKS)
            .map(|d| self.engine.shared.deck_status[d].position.get())
            .collect();
        self.drop_sandbox();
        let r = self.engine.restart(&self.cfg.audio, self.demo_mode);
        self.reload_decks_after_restart(ctx);
        for (d, p) in pos.into_iter().enumerate() {
            if self.decks[d].loaded.is_some() {
                self.engine.send(Command::Seek {
                    deck: d,
                    seconds: p,
                });
            }
        }
        self.audio_lost_reported = false;
        match r {
            Ok(()) => self.set_status(tr("Audiogerät wieder verbunden"), false),
            Err(e) => self.set_status(
                tf!(
                    "Audiogerät nicht verfügbar ({e}) – CrateDeck läuft stumm weiter",
                    "Audio device not available ({e}) – CrateDeck keeps running muted"
                ),
                true,
            ),
        }
    }

    /// Re-send the loaded tracks after the audio stream was rebuilt.
    pub fn reload_decks_after_restart(&mut self, ctx: &egui::Context) {
        let sr = self.engine.sample_rate();
        for d in 0..NUM_DECKS {
            let Some(info) = self.decks[d].loaded.clone() else {
                continue;
            };
            if info.buffer.sample_rate == sr {
                self.send_load(d, &info, None, false);
            } else if info.id != 0 {
                self.decks[d].loaded = None;
                self.load_track(d, info.id, ctx);
            }
        }
        self.apply_mixer_settings();
        if !self.demo_mode && self.cfg.timecode.enabled {
            self.restart_timecode();
        }
    }

    // ----- worker messages --------------------------------------------------

    fn drain_workers(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::Loaded { deck, gen, info } => {
                    if gen & crate::sandbox_app::MASTER_GEN != 0 {
                        self.master_load_done(deck, gen, *info);
                        continue;
                    }
                    if self.decks[deck].gen != gen {
                        continue;
                    }
                    let info = *info;
                    self.send_load(deck, &info, None, false);
                    // Stem channels back to neutral for the new track (setting).
                    if self.cfg.reset_stems_on_load {
                        let p = &self.engine.shared.decks[deck];
                        for k in 0..4 {
                            p.stems[k].set(1.0);
                            p.stem_filter[k].set(0.0);
                            self.ctl.state.stem_prev[deck][k].set(1.0);
                        }
                        self.decks[deck].stem_preset_undo = None;
                    }
                    if self.cfg.reset_key_on_load {
                        self.ctl.set_key_shift(deck, 0);
                    }
                    // Auto-Gain: known loudness right away, otherwise neutral until measured.
                    self.decks[deck].auto_gain = None;
                    if self.cfg.auto_gain {
                        self.engine.shared.decks[deck].gain.set(1.0);
                        if let Some(lufs) = self.library.get(info.id).and_then(|t| t.loudness) {
                            self.apply_auto_gain(deck, lufs);
                        }
                    }
                    let d = &mut self.decks[deck];
                    d.loading = None;
                    d.play_secs = 0.0;
                    d.recorded = false;
                    self.set_status(
                        format!(
                            "Deck {}: {}",
                            crate::shortcuts::deck_letter(deck),
                            info.title
                        ),
                        false,
                    );
                    self.decks[deck].loaded = Some(info);
                }
                WorkerMsg::StemProgress {
                    deck,
                    gen,
                    progress,
                } => {
                    if self.decks[deck].gen == gen {
                        self.decks[deck].stem_progress = Some(progress);
                    }
                }
                WorkerMsg::StemsReady {
                    deck,
                    gen,
                    stems,
                    source,
                } => {
                    if self.decks[deck].gen == gen {
                        self.decks[deck].stem_progress = None;
                        self.decks[deck].stem_source = Some(source);
                        self.engine.send(Command::SetStems { deck, stems });
                    }
                }
                WorkerMsg::Loudness {
                    deck,
                    gen,
                    track,
                    lufs,
                } => {
                    let _ = self.library.update(track, |t| t.loudness = Some(lufs));
                    if self.decks[deck].gen == gen {
                        self.apply_auto_gain(deck, lufs);
                    }
                }
                WorkerMsg::StemsCached { track, source } => {
                    let _ = self.library.update(track, |t| {
                        t.stems_cached = true;
                        t.stems_source = source;
                    });
                    // New stems: find the vocals again.
                    self.queue_vocals(&[track], ctx);
                }
                WorkerMsg::LoadFailed { deck, gen, error } => {
                    if gen & crate::sandbox_app::MASTER_GEN != 0 {
                        if self.sandbox.master_gens[deck] == gen {
                            self.automix_load_failed();
                            self.set_status(
                                tf!("Laden fehlgeschlagen: {error}", "Loading failed: {error}"),
                                true,
                            );
                        }
                    } else if self.decks[deck].gen == gen {
                        self.decks[deck].loading = None;
                        self.set_status(
                            tf!("Laden fehlgeschlagen: {error}", "Loading failed: {error}"),
                            true,
                        );
                    }
                }
                WorkerMsg::Analyzed { track, result } => {
                    self.analyzer.finished(track);
                    if let Some(lufs) = result.loudness_lufs {
                        let _ = self.library.update(track, |t| t.loudness = Some(lufs));
                        for d in 0..NUM_DECKS {
                            if self.decks[d].loaded.as_ref().is_some_and(|l| l.id == track) {
                                self.apply_auto_gain(d, lufs);
                            }
                        }
                    }
                    let key = result.key.map(|k| k.camelot_string());
                    if let Err(e) = self.library.set_analysis(
                        track,
                        result.bpm,
                        result.grid_offset_sec,
                        key.clone(),
                    ) {
                        tracing::warn!("Analyse konnte nicht gespeichert werden: {e}");
                    }
                    if let Err(e) = self.library.set_analysis_grid(track, result.grid.clone()) {
                        tracing::warn!("Raster konnte nicht gespeichert werden: {e}");
                    }
                    // Phrases (and hot cues on their borders, empty slots
                    // only) before the mix points, which follow them.
                    // A deck that has the track loaded keeps its cues; the
                    // new ones come with the next load (never under a
                    // playing track).
                    let loaded = (0..NUM_DECKS)
                        .any(|d| self.decks[d].loaded.as_ref().is_some_and(|l| l.id == track));
                    if let Err(e) = self.library.set_phrases(
                        track,
                        result.phrases.clone(),
                        result.overview.clone(),
                        self.cfg.phrase_cues && !loaded,
                        32,
                    ) {
                        tracing::warn!("Phrasen konnten nicht gespeichert werden: {e}");
                    }
                    if let Err(e) = self.library.set_audible(track, result.audible) {
                        tracing::warn!("Mix-Punkte konnten nicht gespeichert werden: {e}");
                    }
                    // The library decides: locked/imported/manual grids are kept.
                    let grid = self
                        .library
                        .get(track)
                        .map(|t| (t.bpm, t.grid_offset, Arc::new(t.beat_grid())));
                    for d in 0..NUM_DECKS {
                        if let Some(l) = self.decks[d].loaded.as_mut() {
                            if l.id == track {
                                if let Some((bpm, off, g)) = grid.clone().filter(|g| g.0 > 0.0) {
                                    l.bpm = bpm;
                                    l.grid_offset = off;
                                    l.grid = g;
                                }
                                if let Some(k) = &key {
                                    l.key = k.clone();
                                }
                                self.engine.send(Command::SetBeatgrid {
                                    deck: d,
                                    track_id: track,
                                    grid: l.grid.clone(),
                                });
                            }
                        }
                    }
                }
                WorkerMsg::AnalysisFailed { track } => {
                    self.analyzer.finished(track);
                    let _ = self.library.update(track, |t| t.analyzed = true);
                }
                WorkerMsg::ImportProgress { done, total } => {
                    self.import_progress = Some((done, total))
                }
                WorkerMsg::ImportDone { tracks, folder } => {
                    self.import_progress = None;
                    let n_found = tracks.len();
                    let mut n_new = 0;
                    match self.library.add_scanned(tracks) {
                        Ok(ids) => {
                            n_new = ids.len();
                            self.set_status(
                                tf!(
                                    "{} neue Tracks importiert ({} gefunden)",
                                    "{} new tracks imported ({} found)",
                                    ids.len(),
                                    n_found
                                ),
                                false,
                            );
                            // Connected crates get the new files of their folder.
                            let _ = self.library.update_linked_crates(&ids);
                            let opts = self.bpm_options();
                            for id in ids {
                                if let Some(p) = self.library.get(id).map(|t| t.path.clone()) {
                                    self.analyzer.queue(id, p, opts, ctx);
                                }
                            }
                        }
                        Err(e) => self.set_status(
                            tf!("Import fehlgeschlagen: {e}", "Import failed: {e}"),
                            true,
                        ),
                    }
                    if let Some(f) = folder {
                        let _ = self.library.add_folder(f.clone());
                        if !self.drive_synced(&f, n_new) {
                            self.apply_import_mode(&f);
                        }
                        self.restart_watcher(ctx);
                    }
                    self.browser.view_key = None;
                }
                WorkerMsg::External(r) => match r {
                    Ok(ext) => match self.library.merge_external(ext) {
                        Ok((added, updated, lists)) => {
                            self.set_status(
                                tf!("Import: {added} neu, {updated} aktualisiert, {lists} Playlists", "Import: {added} new, {updated} updated, {lists} playlists"),
                                false,
                            );
                            self.queue_unanalyzed(ctx);
                            self.browser.view_key = None;
                        }
                        Err(e) => self.set_status(
                            tf!("Import fehlgeschlagen: {e}", "Import failed: {e}"),
                            true,
                        ),
                    },
                    Err(e) => self.set_status(
                        tf!("Import fehlgeschlagen: {e}", "Import failed: {e}"),
                        true,
                    ),
                },
                WorkerMsg::SampleReady {
                    slot,
                    gen,
                    buffer,
                    beats_guess,
                } => self.sampler_loaded(slot, gen, Ok((buffer, beats_guess))),
                WorkerMsg::SampleFailed { slot, gen, error } => {
                    self.sampler_loaded(slot, gen, Err(error))
                }
                WorkerMsg::SamplesScanned(found) => self.samples_scanned(found),
                WorkerMsg::SamplesChanged => self.samples_rescan(),
                WorkerMsg::PreviewReady(buf, path) => {
                    if self.samples.preview.as_deref() == Some(path.as_path()) {
                        self.engine.send(Command::SamplerPreview(Some(buf)));
                    }
                }
                WorkerMsg::EditorWave {
                    slot,
                    peaks,
                    samples,
                    sample_rate,
                } => {
                    if let Some(ed) = self.sampler.editor.as_mut().filter(|e| e.slot == slot) {
                        ed.duration = samples.len() as f64 / 2.0 / sample_rate.max(1) as f64;
                        ed.wave = Some(peaks);
                        ed.samples = Some((samples, sample_rate));
                    }
                }
                WorkerMsg::SampleRecorded {
                    slot,
                    beats,
                    result,
                } => self.sample_recorded(slot, beats, result),
                WorkerMsg::FilesGone => self.files.dirty = true,
                WorkerMsg::Vocals { track, regions } => {
                    self.vocals_jobs.remove(&track);
                    if let Some(r) = regions {
                        let _ = self.library.set_vocals(track, r);
                    }
                }
                WorkerMsg::AnalysisDeferred { track } => {
                    self.analyzer.finished(track);
                    self.drives.deferred_analysis.push(track);
                }
                WorkerMsg::StemsDeferred { track } => self.drives.deferred_stems.push(track),
                WorkerMsg::NewFiles(files) => {
                    // Moved files keep their track (cues, lists); only the
                    // rest is scanned as new.
                    let new = self.library.adopt_moved_files(files);
                    self.files.dirty = true;
                    if !new.is_empty() {
                        workers::spawn_scan_files(new, self.tx.clone(), ctx.clone());
                    }
                }
            }
        }
    }

    // ----- input ------------------------------------------------------------

    /// Run an action that needs the GUI (or forward to the control layer).
    pub fn perform(&mut self, action: Action, pressed: bool, ctx: &egui::Context) {
        if self.ctl.perform(action, pressed) || !pressed {
            return;
        }
        match action {
            Action::Deck(d, DeckAction::Load) => {
                if let Some(id) = self.browser.selected {
                    self.load_track(d, id, ctx);
                }
            }
            Action::SidebarStep(s) => {
                if pressed {
                    crate::ui::sidebar::step(self, i32::from(s));
                }
            }
            Action::LibUp | Action::LibDown => {
                let v = &self.browser.view;
                if v.is_empty() {
                    return;
                }
                let idx = self
                    .browser
                    .selected
                    .and_then(|s| v.iter().position(|x| *x == s));
                let next = match (idx, action) {
                    (None, _) => 0,
                    (Some(i), Action::LibUp) => i.saturating_sub(1),
                    (Some(i), _) => (i + 1).min(v.len() - 1),
                };
                self.browser.selected = Some(v[next]);
                self.browser.selection.set_single(v[next]);
                self.browser.scroll_to_selected = true;
            }
            Action::Deck(d, DeckAction::KeySync) => self.key_sync_status(d),
            Action::Deck(d, DeckAction::MixLink) => self.toggle_link(d),
            Action::Deck(d, a) => {
                if let Some(g) = crate::grid_edit::GridAction::from_deck_action(a) {
                    self.grid_action_status(d, g);
                }
            }
            Action::SamplerPage => self.sampler.page = 1 - self.sampler.page.min(1),
            Action::SampleRecord => self.sample_rec_toggle(),
            Action::AutomixToggle => self.automix_toggle(),
            Action::AutomixSkip => {
                if let Err(e) = self.automix_skip() {
                    self.set_status(e, true);
                }
            }
            Action::GridToggle => self.toggle_grid(),
            Action::ChannelFx(k) => {
                self.set_channel_fx(core_audio::color_fx::ChannelFx::from_u32(k as u32))
            }
            Action::ChannelFxNext => {
                let all = core_audio::color_fx::ChannelFx::ALL;
                let cur = self.engine.shared.mixer.channel_fx.get() as usize;
                self.set_channel_fx(all[(cur + 1) % all.len()]);
            }
            Action::AutomixReselect => {
                if let Err(e) = self.automix_reselect() {
                    self.set_status(e, true);
                }
            }
            Action::FocusSearch => self.browser.focus_search = true,
            Action::ToggleRecord => self.toggle_recording(),
            Action::Sandbox => self.toggle_sandbox(),
            _ => {}
        }
    }

    /// Start or stop recording the master output.
    pub fn toggle_recording(&mut self) {
        let rec = self.engine.recorder();
        if rec.is_recording() {
            rec.stop();
            self.set_status(tr("Aufnahme beendet"), false);
        } else {
            let dir = self
                .cfg
                .record_dir
                .clone()
                .unwrap_or_else(config::default_record_dir);
            if let Err(e) = std::fs::create_dir_all(&dir) {
                self.set_status(
                    tf!(
                        "Aufnahmeordner nicht verfügbar: {e}",
                        "Recording folder not available: {e}"
                    ),
                    true,
                );
                return;
            }
            let stamp = chrono_like_stamp();
            let path = dir.join(format!(
                "{} {stamp}.{}",
                config::APP_NAME,
                self.cfg.record_format.extension()
            ));
            rec.start(
                path.clone(),
                self.cfg.record_format,
                self.engine.sample_rate(),
            );
            self.set_status(
                tf!("Aufnahme läuft: {}", "Recording: {}", path.display()),
                false,
            );
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let events: Vec<egui::Event> = ctx.input(|i| i.events.clone());
        // Key capture for the shortcut editor.
        if let Some(id) = self.settings.capture.clone() {
            for e in &events {
                if let egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    modifiers,
                    ..
                } = e
                {
                    let k = physical_key.unwrap_or(*key);
                    if k != Key::Escape {
                        let combo = KeyCombo::from_event(k, *modifiers).to_string();
                        // Remove the combo from other actions.
                        self.cfg.shortcuts.retain(|_, v| v != &combo);
                        self.cfg.shortcuts.insert(id.clone(), combo);
                        self.rebuild_keymap();
                    }
                    self.settings.capture = None;
                    return;
                }
            }
            return;
        }
        if ctx.wants_keyboard_input() {
            // Typing in a text field: still allow leaving it with Escape.
            return;
        }
        for e in events {
            if let egui::Event::Key {
                key,
                physical_key,
                pressed,
                repeat,
                modifiers,
            } = e
            {
                let k = physical_key.unwrap_or(key);
                if repeat {
                    if pressed && matches!(k, Key::ArrowUp | Key::ArrowDown) {
                        // allow auto-repeat for list navigation
                    } else {
                        continue;
                    }
                }
                // Space previews the selected track (unless Space is bound).
                if pressed
                    && k == Key::Space
                    && modifiers.is_none()
                    && !self.keymap.iter().any(|(c, _)| c.matches(k, modifiers))
                {
                    if let Some(id) = self.preview.track.or(self.browser.selected) {
                        self.preview_toggle(id, ctx);
                    }
                    continue;
                }
                if pressed {
                    let found = self
                        .keymap
                        .iter()
                        .find(|(c, _)| c.matches(k, modifiers))
                        .map(|(_, a)| *a);
                    if let Some(a) = found {
                        if a.is_momentary() {
                            self.held.insert(k, a);
                        }
                        self.perform(a, true, ctx);
                    }
                } else if let Some(a) = self.held.remove(&k) {
                    // Release the action the key pressed (whatever the
                    // modifiers are now).
                    self.perform(a, false, ctx);
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let (files, pointer, width) = ctx.input(|i| {
            (
                i.raw.dropped_files.clone(),
                i.pointer.latest_pos(),
                i.screen_rect().width(),
            )
        });
        if files.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = files.into_iter().filter_map(|f| f.path).collect();
        // Dropped onto a sampler pad (areas from the last frame)?
        if let (Some(p), Some(path)) = (pointer, paths.first()) {
            let hit = self
                .sampler
                .pad_rects
                .iter()
                .find(|(_, r)| r.contains(p))
                .map(|(k, _)| *k);
            if let Some(slot) = hit {
                if workers::is_playable(path) {
                    self.sampler_set_file(slot, path.clone(), None, None, ctx);
                }
                return;
            }
        }
        let deck_zone = pointer
            .map(|p| p.y < ctx.screen_rect().height() * 0.62)
            .unwrap_or(false);
        if paths.len() == 1 && workers::is_playable(&paths[0]) && deck_zone {
            let deck = if pointer.map(|p| p.x < width / 2.0).unwrap_or(true) {
                0
            } else {
                1
            };
            let p = paths[0].clone();
            self.load_file(deck, &p, ctx);
            return;
        }
        let mut audio = Vec::new();
        for p in paths {
            if p.is_dir() {
                workers::spawn_import(p, self.tx.clone(), ctx.clone());
            } else if workers::is_playable(&p) {
                audio.push(p);
            }
        }
        if !audio.is_empty() {
            workers::spawn_scan_files(audio, self.tx.clone(), ctx.clone());
        }
    }

    // ----- MIDI -------------------------------------------------------------

    /// The selected and downloaded AI stem model, if any.
    pub fn stem_model(&self) -> Option<&'static crate::ai_stems::ModelInfo> {
        self.cfg
            .stem_model
            .as_deref()
            .and_then(crate::ai_stems::model)
            .filter(|m| crate::ai_stems::is_installed(m))
    }

    /// Set the deck trim from the track loudness (Auto-Gain). Only while the
    /// deck is not playing, so an audible track never jumps in level.
    pub fn apply_auto_gain(&mut self, deck: usize, lufs: f64) {
        if !self.cfg.auto_gain || self.engine.shared.deck_status[deck].playing.get() {
            return;
        }
        let db = analysis::loudness::auto_gain_db(lufs, self.cfg.auto_gain_target as f64);
        self.engine.shared.decks[deck]
            .gain
            .set(core_audio::dsp::db_to_gain(db as f32));
        self.decks[deck].auto_gain = Some((db, lufs));
    }

    /// (Re)start or stop the timecode vinyl input according to the settings.
    pub fn restart_timecode(&mut self) {
        let cfg = self.cfg.timecode.clone();
        match self.engine.set_timecode(&cfg) {
            Ok(()) => {
                self.timecode_error = None;
                self.apply_saved_modes();
            }
            Err(e) => {
                self.set_status(tf!("Timecode-Eingang: {e}", "Timecode input: {e}"), true);
                self.timecode_error = Some(e);
            }
        }
    }

    /// Put the saved timecode mode of every deck back. Without a timecode
    /// signal the deck runs internally until one comes (`pump_timecode_modes`).
    pub fn apply_saved_modes(&mut self) {
        for d in 0..core_audio::NUM_DECKS {
            let p = &self.engine.shared.decks[d];
            let saved = self.cfg.timecode.modes[d];
            if saved != 2 && p.vinyl_signal.get() < 0.3 {
                p.tc_mode.set(2);
                self.tc_waiting[d] = true;
            } else {
                p.tc_mode.set(saved);
                self.tc_waiting[d] = false;
            }
        }
    }

    /// A waiting deck gets its saved mode as soon as a signal is there.
    fn pump_timecode_modes(&mut self) {
        // Decks marked "live" start as live decks once the input runs.
        let input = self.engine.shared.live.rate.get() != 0;
        for d in 0..core_audio::NUM_DECKS {
            if !input {
                self.live_auto[d] = false;
            } else if self.cfg.timecode.sources[d] == 1
                && !self.live_auto[d]
                && !self.engine.shared.decks[d].live.get()
                && self.cfg.timecode.channels[d].is_some()
            {
                self.live_auto[d] = true;
                crate::ui::live_ui::toggle_live(self, d);
            }
        }
        for d in 0..core_audio::NUM_DECKS {
            if self.tc_waiting[d] && self.engine.shared.decks[d].vinyl_signal.get() > 0.3 {
                self.engine.shared.decks[d]
                    .tc_mode
                    .set(self.cfg.timecode.modes[d]);
                self.tc_waiting[d] = false;
            }
        }
    }

    /// (Re)start or stop the MCP server according to the settings.
    pub fn restart_mcp(&mut self, ctx: &egui::Context) {
        self.mcp = None;
        self.mcp_rx = None;
        self.mcp_error = None;
        // CRATEDECK_MCP_PORT forces the server on (also in demo mode) – used for
        // automated end-to-end checks.
        let forced: Option<u16> = std::env::var("CRATEDECK_MCP_PORT")
            .ok()
            .and_then(|p| p.parse().ok());
        if forced.is_none() && (!self.cfg.mcp_enabled || self.demo_mode) {
            return;
        }
        match crate::mcp::start(forced.unwrap_or(self.cfg.mcp_port), ctx.clone()) {
            Ok((server, rx)) => {
                self.mcp = Some(server);
                self.mcp_rx = Some(rx);
            }
            Err(e) => {
                self.set_status(format!("MCP-Server: {e}"), true);
                self.mcp_error = Some(e);
            }
        }
    }

    /// Execute pending MCP tool calls (GUI thread, between frames).
    fn drain_mcp(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.mcp_rx.clone() else {
            return;
        };
        while let Ok(call) = rx.try_recv() {
            let result = crate::mcp_tools::execute(self, ctx, &call.name, &call.args);
            tracing::info!(
                "MCP: {} → {}",
                call.name,
                if result.is_ok() { "ok" } else { "Fehler" }
            );
            let _ = call.reply.send(result);
        }
    }

    fn drain_midi_ui(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.midi.ui_rx.try_recv() {
            match m {
                MidiUi::Action(a) => self.perform(a, true, ctx),
                MidiUi::Pad {
                    deck,
                    pad,
                    pressed,
                    shift,
                } => crate::pads::pad(self, deck, pad, pressed, shift),
                MidiUi::PadMode { deck, mode } => {
                    if deck < NUM_DECKS {
                        self.decks[deck].pad_mode = mode;
                    }
                }
                MidiUi::Browse(n) => {
                    let a = if n < 0 {
                        Action::LibUp
                    } else {
                        Action::LibDown
                    };
                    for _ in 0..n.unsigned_abs().min(32) {
                        self.perform(a, true, ctx);
                    }
                }
                MidiUi::Learned(t, k) => {
                    self.set_status(
                        tf!("MIDI gelernt: {t} ← {k}", "MIDI learned: {t} ← {k}"),
                        false,
                    );
                    if !self.demo_mode {
                        self.save_mapping();
                    }
                }
            }
        }
    }

    // ----- per-frame bookkeeping -------------------------------------------

    fn persist_cues_and_history(&mut self, dt: f64) {
        // The sandbox is not what the audience hears: nothing is saved.
        if self.sandbox_on() {
            return;
        }
        for d in 0..NUM_DECKS {
            let st = &self.engine.shared.deck_status[d];
            let Some(info) = self.decks[d].loaded.as_ref() else {
                continue;
            };
            let id = info.id;
            if id == 0 || st.track_id.get() != id {
                continue;
            }
            let cue = st.cue_point.get();
            let hot: [f64; HOT_CUES] = std::array::from_fn(|i| st.hot_cues[i].get());
            let changed = match self.decks[d].saved_cues {
                Some((c, h)) => {
                    (c - cue).abs() > 1e-6
                        || h.iter().zip(hot.iter()).any(|(a, b)| (a - b).abs() > 1e-6)
                }
                None => true,
            };
            if changed {
                self.decks[d].saved_cues = Some((cue, hot));
                let pos = hot.map(|h| if h >= 0.0 { Some(h) } else { None });
                if let Err(e) = self.library.set_cues(id, cue, pos) {
                    tracing::warn!("Cues konnten nicht gespeichert werden: {e}");
                }
            }
            if st.playing.get() {
                self.decks[d].play_secs += dt;
                if self.decks[d].play_secs > 30.0 && !self.decks[d].recorded {
                    self.decks[d].recorded = true;
                    let _ = self.library.record_play(id);
                }
            }
        }
    }

    /// Playhead for this frame, independent of the audio buffer size and of
    /// irregular callback timing (see [`crate::playhead`]).
    fn update_display_positions(&mut self, raw_dt: f64) {
        let step = self.frame_clock.step(raw_dt);
        let sh = &self.engine.shared;
        let now_ns = sh.epoch.elapsed().as_nanos() as u64;
        for d in 0..NUM_DECKS {
            let snap = sh.deck_status[d].read_position();
            // Unbiased estimate of the audio position right now.
            let audio = core_audio::params::extrapolate(snap, now_ns, 0.1);
            let ui = &mut self.decks[d];
            ui.disp_pos = ui.playhead.advance(step, audio, snap.speed);
        }
    }

    /// Display refresh rate (for the status bar).
    pub fn ui_fps(&self) -> f64 {
        self.frame_clock.fps()
    }

    fn update_meters(&mut self) {
        let sh = &self.engine.shared;
        let decay = 0.86;
        for d in 0..NUM_DECKS {
            for ch in 0..2 {
                let v = sh.deck_status[d].peak[ch].take();
                let m = &mut self.decks[d].meter[ch];
                *m = v.max(*m * decay);
            }
        }
        for ch in 0..2 {
            let v = sh.master.peak[ch].take();
            self.master_meter[ch] = v.max(self.master_meter[ch] * decay);
        }
        // The real master's deck levels: the screen's own, or (sandbox on)
        // those of the frozen master block.
        if self.sandbox.on.is_some() {
            let m = self.engine.master_shared();
            for d in 0..NUM_DECKS {
                for ch in 0..2 {
                    let v = m.deck_status[d].peak[ch].take();
                    let x = &mut self.master_deck_meter[d][ch];
                    *x = v.max(*x * decay);
                }
            }
        } else {
            for d in 0..NUM_DECKS {
                self.master_deck_meter[d] = self.decks[d].meter;
            }
        }
        let sv = sh.sampler_status.peak[0]
            .take()
            .max(sh.sampler_status.peak[1].take());
        self.sampler_meter = sv.max(self.sampler_meter * decay);
        for d in 0..NUM_DECKS {
            for k in 0..4 {
                let v = sh.deck_status[d].stem_peak[k].take();
                let m = &mut self.decks[d].stem_meter[k];
                *m = v.max(*m * decay);
            }
        }
        let c = sh.master.cue_peak.take();
        self.cue_meter = c.max(self.cue_meter * decay);
        // Jog-wheel bend decays back to zero.
        for d in 0..NUM_DECKS {
            let j = &self.ctl.state.jog_bend[d];
            let v = j.get();
            if v != 0.0 {
                let nv = if v.abs() < 0.001 { 0.0 } else { v * 0.8 };
                j.set(nv);
                sh.decks[d].bend.set(nv);
            }
        }
    }

    /// Refresh the browser view if inputs changed.
    pub fn refresh_view(&mut self) {
        let ref_key = crate::ui::browser::deck_a_key(self);
        let key = (
            self.browser.source,
            self.browser.query.clone(),
            self.browser.sort,
            self.browser.ascending,
            self.browser.filter_compat,
            self.browser.filter_stems,
            ref_key.clone(),
            (
                self.browser.filter_missing,
                self.browser.filter_online,
                self.files.revision,
            ),
        );
        let rev = self.library.revision();
        let key_changed = self.browser.view_key.as_ref() != Some(&key);
        let rev_changed = rev != self.browser.view_rev;
        let throttled = self
            .browser
            .last_refresh
            .is_some_and(|t| t.elapsed() < Duration::from_millis(400));
        if key_changed || (rev_changed && !throttled) {
            let sort = if matches!(self.browser.source, Source::History)
                && !key_changed
                && self.browser.sort == SortColumn::Index
            {
                SortColumn::Index
            } else {
                self.browser.sort
            };
            let parsed = library::search::parse(&self.browser.query);
            self.browser.search_warnings = parsed.warnings.clone();
            let files = self.files.now.clone();
            let ctx = library::search::MatchCtx {
                now_secs: library::now_secs(),
                missing: Some(&files.missing),
                offline: Some(&files.offline),
            };
            let mut view = self.library.query_parsed(
                self.browser.source,
                &parsed,
                &ctx,
                sort,
                self.browser.ascending,
            );
            if self.browser.filter_missing {
                view.retain(|id| files.missing.contains(id));
            }
            if self.browser.filter_online {
                view.retain(|id| !files.offline.contains(id));
            }
            let lib = &self.library;
            self.browser.selection.retain(|id| lib.get(id).is_some());
            // Filters: harmonically compatible with deck A / stems available.
            let reference = ref_key.as_deref().and_then(analysis::MusicalKey::parse);
            if self.browser.filter_stems || (self.browser.filter_compat && reference.is_some()) {
                use analysis::key::Compatibility;
                view.retain(|id| {
                    let Some(t) = self.library.get(*id) else {
                        return false;
                    };
                    if self.browser.filter_stems && !t.stems_cached {
                        return false;
                    }
                    if self.browser.filter_compat {
                        if let Some(r) = reference {
                            return analysis::MusicalKey::parse(&t.key).is_some_and(|k| {
                                matches!(
                                    r.compatibility(&k),
                                    Compatibility::Perfect | Compatibility::Compatible
                                )
                            });
                        }
                    }
                    true
                });
            }
            // Tracks the search or a filter hides leave the selection.
            self.browser.selection.restrict_to(&view);
            if self
                .browser
                .selected
                .is_some_and(|s| !self.browser.selection.contains(s) && !view.contains(&s))
            {
                self.browser.selected = self.browser.selection.focus;
            }
            self.browser.view = view;
            self.browser.view_key = Some(key);
            self.browser.view_rev = rev;
            self.browser.last_refresh = Some(Instant::now());
        }
    }

    /// Force the browser to re-query.
    pub fn invalidate_view(&mut self) {
        self.browser.view_key = None;
    }

    /// Create the demo setup used for screenshots and first-time users.
    fn setup_demo(&mut self, ctx: &egui::Context) {
        // CRATEDECK_SHOT_DECKS=4: four-deck view with all decks loaded.
        if std::env::var("CRATEDECK_SHOT_DECKS").as_deref() == Ok("4") {
            self.cfg.deck_count = 4;
            self.ctl.state.four_decks.set(true);
            self.ctl.state.layer[1].set(true);
        }
        // CRATEDECK_SHOT_SAMPLER=1: generated sounds in a few sampler slots,
        // deck B in sampler mode and the sampler bar shown (UI checks only).
        if std::env::var("CRATEDECK_SHOT_SAMPLER").is_ok() {
            let sr = self.engine.sample_rate();
            let names = [
                "Air Horn",
                "Vocal Hey",
                "Drum Loop",
                "Riser",
                "Siren",
                "Clap",
            ];
            for (k, name) in names.iter().enumerate() {
                let len = sr as usize * (1 + k % 3);
                let f = 220.0 * (k + 1) as f32;
                let samples: Vec<f32> = (0..len)
                    .flat_map(|i| {
                        let env = (1.0 - i as f32 / len as f32).max(0.0);
                        let v =
                            (std::f32::consts::TAU * f * i as f32 / sr as f32).sin() * 0.3 * env;
                        [v, v]
                    })
                    .collect();
                let def = &mut self.sampler.bank.slots[k];
                def.name = name.to_string();
                def.path = Some(PathBuf::from(format!("{name}.wav")));
                def.color = library::HOT_CUE_COLORS[k % 8];
                if k == 2 {
                    def.mode = crate::sampler::Mode::Loop;
                    def.sync = true;
                }
                if k == 4 {
                    def.mode = crate::sampler::Mode::Gate;
                }
                self.sampler_apply_params(k);
                self.engine.send(Command::SamplerLoad {
                    slot: k,
                    buffer: Some(Arc::new(core_audio::sampler::SampleBuffer {
                        id: k as u64,
                        samples,
                    })),
                });
            }
            self.engine.send(Command::SamplerTrigger(2));
            self.decks[1].pad_mode = crate::ui::deck::PadMode::Sampler;
            self.cfg.sampler_bar = true;
            let mode = std::env::var("CRATEDECK_SHOT_SAMPLER").unwrap_or_default();
            if mode == "2" {
                // Bank manager + sample list with example rows.
                self.sampler.banks_open = true;
                self.samples.show = true;
                let rows = [
                    ("Air Horn", 1.8, Some(2.0), Some(128.0), "Horn", 3),
                    ("Drum Loop 4 beats", 1.9, Some(4.0), Some(126.0), "Loop", 1),
                    ("Vocal Hey", 0.6, None, None, "Vocal", 0),
                    (
                        "Rec 2026-12-04 15-42 126bpm 8beats",
                        3.8,
                        Some(8.0),
                        Some(126.0),
                        "Loop",
                        1,
                    ),
                ];
                self.samples.list = rows
                    .iter()
                    .map(|(n, d, b, bpm, c, u)| crate::samples::SampleInfo {
                        path: PathBuf::from(format!("{n}.wav")),
                        name: n.to_string(),
                        meta: crate::samples::SampleMeta {
                            category: c.to_string(),
                            duration: *d,
                            beats: *b,
                            bpm: *bpm,
                            size: 0,
                        },
                        used_in: *u,
                    })
                    .collect();
            } else if mode == "3" {
                // Slot editor with a synthetic waveform.
                let peaks: Vec<f32> = (0..800)
                    .map(|i| ((i as f32 * 0.09).sin().abs() * (1.0 - i as f32 / 900.0)).max(0.05))
                    .collect();
                self.sampler.bank.slots[2].start_sec = Some(0.25);
                self.sampler.bank.slots[2].end_sec = Some(2.4);
                self.sampler.bank.slots[2].fade_out_ms = 40.0;
                self.sampler.editor = Some(crate::sampler::EditorState {
                    slot: 2,
                    wave: Some(Arc::new(peaks)),
                    duration: 3.0,
                    samples: None,
                });
            }
        }
        // CRATEDECK_SHOT_SETTINGS=<page index> opens the settings window (UI checks).
        if let Some(tab) = std::env::var("CRATEDECK_SHOT_SETTINGS")
            .ok()
            .and_then(|t| t.parse::<usize>().ok())
        {
            self.settings.open = true;
            self.settings.page =
                crate::ui::settings::Page::ALL[tab % crate::ui::settings::Page::ALL.len()];
        }
        let sr = self.engine.sample_rate();
        // A believable collection to show in the browser.
        let rows: [(&str, &str, &str, f64, &str, f64); 14] = [
            ("Night Signal", "CrateDeck", "Techno", 128.0, "9A", 96.0),
            ("Demo Groove", "CrateDeck", "House", 124.0, "8A", 96.0),
            (
                "Harbour Lights",
                "Kalea Moss",
                "Deep House",
                122.0,
                "5A",
                402.0,
            ),
            (
                "Concrete Bloom",
                "Dario Venn",
                "Techno",
                132.0,
                "10A",
                377.0,
            ),
            (
                "Velvet Static",
                "Nora Linde",
                "Melodic House",
                123.0,
                "2A",
                415.0,
            ),
            (
                "Tidal Memory",
                "Ophir & Sol",
                "Progressive",
                126.0,
                "7A",
                448.0,
            ),
            ("Glass Corridor", "M. Arendt", "Techno", 130.0, "8A", 361.0),
            (
                "Saffron Hour",
                "Lumen Drift",
                "Afro House",
                121.0,
                "11A",
                389.0,
            ),
            (
                "Midnight Ferry",
                "Ilse Varga",
                "Deep House",
                120.0,
                "4A",
                421.0,
            ),
            (
                "Neon Orchard",
                "Tobi Hale",
                "Tech House",
                125.0,
                "6A",
                356.0,
            ),
            (
                "Low Tide Ritual",
                "Kalea Moss",
                "Organic House",
                118.0,
                "3A",
                466.0,
            ),
            (
                "Signal Fires",
                "Dario Venn",
                "Peak Time",
                134.0,
                "12A",
                342.0,
            ),
            ("Paper Planets", "Ruth Calder", "Breaks", 128.0, "9B", 318.0),
            (
                "Amber Room",
                "Ophir & Sol",
                "Melodic Techno",
                124.0,
                "8B",
                437.0,
            ),
        ];
        let tracks: Vec<Track> = rows
            .iter()
            .enumerate()
            .map(|(i, (title, artist, genre, bpm, key, dur))| {
                let mut t = Track {
                    path: PathBuf::from(format!("/demo/{artist} - {title}.wav")),
                    title: title.to_string(),
                    artist: artist.to_string(),
                    genre: genre.to_string(),
                    bpm: *bpm,
                    key: key.to_string(),
                    duration: *dur,
                    analyzed: true,
                    added: 1_700_000_000 + i as u64,
                    ..Default::default()
                };
                t.update_search_text();
                t
            })
            .collect();
        let ids = self.library.add_scanned(tracks).unwrap_or_default();
        if let Ok(l) = self.library.create_list("Warm-up", ListKind::Playlist) {
            let _ = self.library.add_to_list(l, &ids[2..7]);
        }
        if let Ok(l) = self.library.create_list("Peak Time", ListKind::Crate) {
            let _ = self.library.add_to_list(l, &ids[7..12]);
        }
        let _ = self.library.create_list("Closing", ListKind::Playlist);
        self.browser.selected = ids.get(2).copied();
        if let Some(id) = self.browser.selected {
            self.browser.selection.set_single(id);
        }
        // Render and analyse the two demo tracks for the decks.
        let opts = self.bpm_options();
        let deck_n = self.cfg.decks();
        for deck in 0..deck_n {
            let spec = &crate::demo::DEMOS[deck % crate::demo::DEMOS.len()];
            let id = if deck < 2 {
                ids[1 - deck]
            } else {
                ids[deck + 1]
            };
            let samples = crate::demo::render(spec, sr);
            let mono = analysis::downmix_stereo(&samples);
            let res = analysis::analyze_mono(&mono, sr, &opts);
            let key = res.key.map(|k| k.camelot_string()).unwrap_or_default();
            let hot: Vec<f64> = [0.0, 8.0, 16.0, 24.0, 32.0]
                .iter()
                .map(|bars| res.grid_offset_sec + bars * 4.0 * 60.0 / res.bpm.max(1.0))
                .collect();
            let _ = self.library.update(id, |t| {
                t.bpm = res.bpm;
                t.grid_offset = res.grid_offset_sec;
                t.cue_point = res.grid_offset_sec;
                t.key = key.clone();
                for (i, h) in hot.iter().enumerate() {
                    t.hot_cues[i] = Some(library::HotCue {
                        position: *h,
                        color: library::HOT_CUE_COLORS[i],
                        label: String::new(),
                    });
                }
            });
            let track = self.library.get(id).cloned().unwrap_or_default();
            let buf = Arc::new(TrackBuffer::new(id, samples, sr));
            let info = workers::make_loaded(&track, buf);
            let start = if deck == 0 {
                Some(41.3)
            } else {
                Some(track.cue_point + 16.0 * 60.0 / track.bpm.max(1.0))
            };
            self.send_load(deck, &info, start, deck == 0 || deck == 3);
            {
                use analysis::stems::{DspSeparator, StemSeparator};
                let never = std::sync::atomic::AtomicBool::new(false);
                if let Ok(set) = DspSeparator.separate(&info.buffer.samples, sr, &|_| {}, &never) {
                    self.engine.send(Command::SetStems {
                        deck,
                        stems: Arc::new(core_audio::track::StemBuffers {
                            track_id: id,
                            vocals: set.vocals,
                            drums: set.drums,
                            bass: set.bass,
                        }),
                    });
                }
            }
            self.decks[deck].loaded = Some(info);
            self.decks[deck].stem_source = Some("CrateDeck DSP, live".into());
            // CRATEDECK_SHOT_GRID=1 shows deck A in grid mode with a locked,
            // hand-corrected grid (UI checks).
            // CRATEDECK_SHOT_KEY=1: deck A in key mode with a +1 key shift.
            if deck == 0 && std::env::var("CRATEDECK_SHOT_KEY").is_ok() {
                self.decks[0].pad_mode = crate::ui::deck::PadMode::Key;
                self.ctl.set_key_shift(0, 1);
            }
            if deck == 0 && std::env::var("CRATEDECK_SHOT_GRID").is_ok() {
                self.decks[0].pad_mode = crate::ui::deck::PadMode::Grid;
                let _ = self
                    .library
                    .set_manual_grid(id, track.bpm, track.grid_offset);
            }
        }
        let sh = &self.engine.shared;
        sh.mixer.crossfader.set(-0.35);
        sh.decks[0].eq[0].set(core_audio::dsp::eq_knob_to_gain(0.62));
        sh.decks[1].eq[0].set(core_audio::dsp::eq_knob_to_gain(0.18));
        sh.decks[1].filter.set(0.35);
        sh.decks[1].fader.set(0.72);
        sh.decks[1].pfl.set(true);
        // Show the stem pads in use: deck B plays without vocals.
        sh.decks[1].stems[0].set(0.0);
        sh.decks[0].keylock.set(true);
        sh.fx[0].enabled.set(true);
        self.engine.send(Command::SetSync { deck: 1, on: true });
        self.engine.send(Command::AutoLoop {
            deck: 1,
            beats: 8.0,
        });
        // CRATEDECK_SOAK_SECS: Automix over generated demo files (with stems,
        // echo-out and a running sampler loop) for a memory soak.
        if std::env::var("CRATEDECK_SOAK_SECS").is_ok() {
            let dir = std::env::temp_dir().join("cratedeck-soak");
            if let Ok(paths) = crate::demo::write_demo_files(&dir) {
                let ids: Vec<TrackId> = paths
                    .iter()
                    .filter_map(|p| self.library.add_file(p).ok())
                    .collect();
                self.cfg.auto_stems = true;
                self.cfg.automix.end_mode = crate::automix::EndMode::Repeat;
                self.cfg.automix.beats = 16;
                self.cfg.automix.echo_out = true;
                self.engine.send(Command::Pause(1));
                let slot = &self.engine.shared.sampler.slots[2];
                slot.mode.set(core_audio::params::SampleMode::Loop as u32);
                slot.sync.set(true);
                slot.beats.set(4.0);
                self.engine.send(Command::SamplerTrigger(2));
                self.automix_add(&ids, false);
                self.automix.show = true;
                self.automix_start();
            }
        }
        // CRATEDECK_SHOT_VARGRID=1: deck A in grid mode with a tempo marker.
        if std::env::var("CRATEDECK_SHOT_VARGRID").is_ok() {
            self.decks[0].pad_mode = crate::ui::deck::PadMode::Grid;
            // At the start position of deck A (the display clock is not running yet).
            self.decks[0].disp_pos = 47.0;
            let _ = self.grid_action(0, crate::grid_edit::GridAction::AddMarker);
            self.decks[0].disp_pos = 48.0;
            let _ = self.grid_action(0, crate::grid_edit::GridAction::BpmDelta(1.5));
        }
        // CRATEDECK_SHOT_PERFORM=1: deck A in FX pad mode with SLIP and a
        // running 1-beat loop (shadow line), deck B in loop mode.
        // CRATEDECK_SHOT_LIBRARY=1: more columns, ratings, colours, a
        // multiple selection and a field search (library screenshot).
        if std::env::var("CRATEDECK_SHOT_LIBRARY").is_ok() {
            use crate::ui::columns::{toggle, Col};
            for c in [Col::Color, Col::Rating, Col::Year, Col::Format, Col::Plays] {
                toggle(&mut self.cfg.browser_columns, c);
            }
            toggle(&mut self.cfg.browser_columns, Col::Stems);
            let ids: Vec<TrackId> = self.library.tracks().iter().map(|t| t.id).collect();
            for (k, id) in ids.iter().enumerate() {
                let _ = self.library.update(*id, |t| {
                    t.rating = (k % 6) as u8;
                    t.year = 2015 + (k as u32 % 10);
                    t.color = (k % 3 == 0).then(|| crate::ui::browser::TRACK_COLORS[k % 8]);
                    t.file_format = if k % 2 == 0 {
                        "MP3".into()
                    } else {
                        "FLAC".into()
                    };
                    t.bitrate = if k % 2 == 0 { 320 } else { 1411 };
                });
            }
            self.browser.query = "bpm:118-130 -genre:techno".into();
            // Playlist folders, a smart playlist, a session, suggestions.
            if let Ok(f) = self.library.create_list_folder("Gigs 2026", None) {
                let lists: Vec<u64> = self.library.lists().iter().map(|l| l.id).collect();
                for l in lists.into_iter().take(2) {
                    let _ = self.library.move_to_folder(l, Some(f));
                }
                let _ = self.library.create_smart(library::SmartList {
                    name: "Peak time".into(),
                    folder: Some(f),
                    rules: "bpm:>=124 rating:>=3".into(),
                    ascending: true,
                    ..Default::default()
                });
            }
            self.browser.show_suggest = true;
            // Phrases and vocals (as the analysis and the vocal stem would
            // give them) and a running preview.
            use analysis::phrases::{Phrase, PhraseKind as K};
            for (k, id) in ids.iter().enumerate() {
                let Some(dur) = self.library.get(*id).map(|t| t.duration) else {
                    continue;
                };
                let cut = [0.0, 0.16, 0.42, 0.52, 0.6, 0.86, 1.0];
                let kinds = [K::Intro, K::Main, K::Break, K::Build, K::Main, K::Outro];
                let phrases = kinds
                    .iter()
                    .enumerate()
                    .map(|(i, kind)| Phrase {
                        start: cut[i] * dur,
                        end: cut[i + 1] * dur,
                        kind: *kind,
                    })
                    .collect();
                let overview = (0..analysis::OVERVIEW_POINTS)
                    .map(|i| {
                        let x = i as f64 / analysis::OVERVIEW_POINTS as f64;
                        let loud = if (0.16..0.42).contains(&x) || (0.6..0.86).contains(&x) {
                            1.0
                        } else {
                            0.55
                        };
                        (loud * (200.0 + 50.0 * (i as f64 * 0.7).sin())) as u8
                    })
                    .collect();
                let _ = self.library.set_phrases(*id, phrases, overview, false, 32);
                let vocals = if k % 3 == 2 {
                    Vec::new()
                } else {
                    vec![(0.2 * dur, 0.38 * dur), (0.64 * dur, 0.8 * dur)]
                };
                let _ = self.library.set_vocals(*id, vocals);
            }
            if let Some(&pid) = ids.get(2) {
                let start = self
                    .library
                    .get(pid)
                    .map(crate::preview_player::start_position)
                    .unwrap_or(0.0);
                self.preview.track = Some(pid);
                let samples: Vec<f32> = (0..44_100 * 60)
                    .flat_map(|i| {
                        let v = (i as f32 * 0.03).sin() * 0.05;
                        [v, v]
                    })
                    .collect();
                self.engine.send(Command::PreviewPlay(Arc::new(
                    core_audio::preview::PreviewBuffer {
                        track: pid,
                        samples,
                        rate: 44_100,
                        offset_secs: start,
                    },
                )));
            }
            let v: Vec<TrackId> = ids.iter().copied().take(6).collect();
            self.browser.selection.click(&v, v[1], false, false);
            self.browser.selection.click(&v, v[4], true, false);
        }
        // CRATEDECK_SHOT_LIVE=1: on air to a local receiver, sandbox on.
        if std::env::var("CRATEDECK_SHOT_LIVE").is_ok() {
            self.start_demo_broadcast();
            self.cfg.audio.cue_split = true;
            self.toggle_sandbox();
        }
        if std::env::var("CRATEDECK_SHOT_PERFORM").is_ok() {
            self.set_channel_fx(core_audio::color_fx::ChannelFx::DubEcho);
            self.engine.shared.decks[1].filter.set(0.45);
            self.decks[0].pad_mode = crate::ui::deck::PadMode::Fx;
            self.decks[1].pad_mode = crate::ui::deck::PadMode::Loop;
            self.engine.shared.decks[0].slip.set(true);
            self.engine.send(Command::AutoLoop {
                deck: 0,
                beats: 1.0,
            });
        }
        // CRATEDECK_SHOT_SYNC=1: deck B plays along with SYNC (aligned grids).
        if std::env::var("CRATEDECK_SHOT_SYNC").is_ok() {
            self.engine.send(Command::ReloopExit(1));
            self.engine.send(Command::Play(1));
        }
        // CRATEDECK_SHOT_AUTOMIX=1: Automix running with a queue (UI checks).
        if std::env::var("CRATEDECK_SHOT_AUTOMIX").is_ok() {
            let loaded: Vec<TrackId> = (0..NUM_DECKS)
                .filter_map(|d| self.decks[d].loaded.as_ref().map(|l| l.id))
                .collect();
            let ids: Vec<TrackId> = self
                .library
                .tracks()
                .iter()
                .map(|t| t.id)
                .filter(|id| !loaded.contains(id))
                .take(6)
                .collect();
            self.automix_add(&ids, false);
            self.automix.show = true;
            self.automix_start();
        }
        let _ = ctx;
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        // CRATEDECK_SHOT_PERFORM: link A → B once the decks run (shows the
        // link symbol and the countdown).
        if self.screenshot.as_ref().is_some_and(|s| s.frames == 20)
            && std::env::var("CRATEDECK_SHOT_PERFORM").is_ok()
        {
            if let Err(e) = self.link_mix_points(0, Some(1)) {
                tracing::warn!("Demo-Link: {e}");
            }
        }
        let Some(s) = self.screenshot.as_mut() else {
            return;
        };
        s.frames += 1;
        let mut done = None;
        ctx.input(|i| {
            for e in &i.raw.events {
                if let egui::Event::Screenshot { image, .. } = e {
                    done = Some(image.clone());
                }
            }
        });
        if let Some(img) = done {
            let path = s.path.clone();
            match save_png(&path, &img) {
                Ok(()) => {
                    tracing::info!("Bildschirmfoto gespeichert: {}", path.display());
                    let s = &self.frame_stats[self.frame_stats.len().min(30)..];
                    if !s.is_empty() {
                        let n = s.len() as f64;
                        let avg_dt = s.iter().map(|x| x.0).sum::<f64>() / n;
                        let max_dt = s.iter().map(|x| x.0).fold(0.0, f64::max);
                        let avg_cost = s.iter().map(|x| x.1).sum::<f64>() / n;
                        let max_cost = s.iter().map(|x| x.1).fold(0.0, f64::max);
                        tracing::info!(
                            "Frames: Abstand Ø {:.1} ms (max {:.1}), UI-Rechenzeit Ø {:.1} ms (max {:.1})",
                            avg_dt * 1e3, max_dt * 1e3, avg_cost * 1e3, max_cost * 1e3
                        );
                    }
                }
                Err(e) => tracing::error!("Bildschirmfoto fehlgeschlagen: {e}"),
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // CRATEDECK_SHOT_FRAMES lets diagnostics run longer (e.g. to record pacing).
        let wait: u32 = std::env::var("CRATEDECK_SHOT_FRAMES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(120);
        // CRATEDECK_SOAK_SECS: long-running check (Automix soak), screenshot at the end.
        let soak = std::env::var("CRATEDECK_SOAK_SECS")
            .ok()
            .and_then(|v| v.parse::<f64>().ok());
        let due = match soak {
            Some(t) => s.started.elapsed().as_secs_f64() >= t,
            None => s.frames >= wait,
        };
        // A minimised window has a 0×0 framebuffer (egui_glow panics on a
        // screenshot then): restore it and wait.
        if due
            && ctx.input(|i| i.viewport().minimized == Some(true) || i.screen_rect().width() < 1.0)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            return;
        }
        if due && !s.requested {
            s.requested = true;
            s.requested_at = s.frames;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        if s.requested && s.frames > s.requested_at + 480 {
            tracing::error!("Bildschirmfoto: keine Antwort vom Renderer");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn save_png(path: &std::path::Path, img: &egui::ColorImage) -> Result<(), String> {
    if let Some(d) = path.parent() {
        if !d.as_os_str().is_empty() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let w = std::io::BufWriter::new(file);
    let mut enc = png::Encoder::new(w, img.size[0] as u32, img.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    let mut data = Vec::with_capacity(img.pixels.len() * 4);
    for p in &img.pixels {
        data.extend_from_slice(&[p.r(), p.g(), p.b(), 255]);
    }
    writer.write_image_data(&data).map_err(|e| e.to_string())
}

/// `YYYY-MM-DD HH-MM-SS` in UTC without pulling in a date crate.
pub(crate) fn chrono_like_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = secs / 86_400;
    let rem = secs % 86_400;
    // Civil-from-days (Howard Hinnant).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02} {:02}-{:02}-{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

impl eframe::App for CrateDeckApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f64().min(0.5);
        self.last_frame = now;
        self.engine.maintenance();
        self.pump_timecode_modes();
        if self.engine.device_lost() && !self.audio_lost_reported {
            self.audio_lost_reported = true;
            self.set_status(
                tr("Audiogerät getrennt – Gerät anschließen und oben auf „neu verbinden“ klicken"),
                true,
            );
        }
        self.drain_workers(ctx);
        self.drain_midi_ui(ctx);
        self.drain_mcp(ctx);
        self.handle_dropped_files(ctx);
        self.handle_keys(ctx);
        self.update_meters();
        self.sample_rec_poll();
        self.automix_tick(ctx);
        self.mix_link_tick();
        self.library_io_tick();
        self.library_tick();
        self.drives_tick(ctx);
        self.vocals_tick(ctx);
        self.preview_tick();
        self.broadcast_tick();
        self.sandbox_tick();
        self.clock_tick();
        self.link_tick();
        self.upnp_tick();
        self.ctl.state.four_decks.set(self.cfg.decks() == 4);
        self.controller_tick(ctx);
        self.update_display_positions(dt);
        self.persist_cues_and_history(dt);
        self.refresh_view();

        ui::draw(self, ctx);

        if self.screenshot.is_some() {
            self.frame_stats.push((dt, now.elapsed().as_secs_f64()));
        }
        self.handle_screenshot(ctx);
        let busy = (0..NUM_DECKS).any(|d| self.engine.shared.deck_status[d].playing.get())
            || self.screenshot.is_some()
            || self.engine.recorder().is_recording();
        if busy {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop_clock();
        self.stop_link();
        self.stop_script();
        self.midi_leds_off();
        // Last bytes of the stream.
        if let Some(b) = self.broadcast.running.take() {
            b.finish();
        }
        if self.engine.recorder().is_recording() {
            self.engine.recorder().stop();
        }
        if !self.demo_mode {
            self.cfg.ui_zoom = self.cfg.ui_zoom.clamp(0.6, 2.0);
            self.cfg.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_format() {
        let s = chrono_like_stamp();
        assert_eq!(s.len(), 19);
        assert!(s.starts_with("20"));
    }
}
