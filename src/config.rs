//! Application settings, stored as TOML in the user's config directory.

use std::collections::BTreeMap;
use std::path::PathBuf;

use core_audio::{AudioConfig, RecordFormat};
use serde::{Deserialize, Serialize};

use crate::shortcuts::default_shortcuts;

/// All persistent settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Audio device settings.
    pub audio: AudioConfig,
    /// Default pitch range (0.08, 0.16, 0.5).
    pub pitch_range: f32,
    /// Keylock enabled by default on load.
    pub keylock_default: bool,
    /// Quantize hot cues / loops.
    pub quantize: bool,
    /// Lower end of the BPM detection range.
    pub bpm_min: f64,
    /// Crossfader curve 0..1.
    pub crossfader_curve: f32,
    /// Keyboard shortcuts: action id → key combination.
    pub shortcuts: BTreeMap<String, String>,
    /// MIDI input device to open on start.
    pub midi_device: Option<String>,
    /// Sharing tempo and bars: MIDI Clock out (and later Ableton Link).
    #[serde(default)]
    pub sync: SyncConfig,
    /// HID controllers.
    pub hid: HidConfig,
    /// UPnP / DLNA / Sonos speakers.
    pub upnp: UpnpConfig,
    /// Lighting a controller has on its own (base of the Starlight): its
    /// own show, the level of the deck, or dark.
    #[serde(default)]
    pub midi_base_light: midi::raw::BaseLight,
    /// Recording format.
    pub record_format: RecordFormat,
    /// Folder for recordings.
    pub record_dir: Option<PathBuf>,
    /// UI zoom factor.
    pub ui_zoom: f32,
    /// Seconds visible in the detail waveform.
    pub waveform_seconds: f32,
    /// Watch imported folders for new files.
    pub watch_folders: bool,
    /// Timecode vinyl (DVS) input.
    pub timecode: core_audio::timecode::TimecodeConfig,
    /// AI model (id) for stem separation; None = DSP.
    pub stem_model: Option<String>,
    /// Use the AI model also when loading a track without saved stems.
    pub stem_model_live: bool,
    /// Keylock quality: Signalsmith Stretch (true) or the light built-in shifter.
    pub keylock_hq: bool,
    /// Set the trim from the track loudness when loading (Auto-Gain).
    pub auto_gain: bool,
    /// Auto-Gain target loudness in LUFS.
    pub auto_gain_target: f32,
    /// Separate stems automatically after loading a track.
    pub auto_stems: bool,
    /// Keep separated stems on disk for next time.
    pub save_stems: bool,
    /// Reset stem volumes and filters to neutral when a new track is loaded.
    pub reset_stems_on_load: bool,
    /// Reset the key shift to 0 when a new track is loaded.
    pub reset_key_on_load: bool,
    /// What KEY SYNC aims for (same key or harmonic).
    pub key_sync_target: analysis::KeySyncTarget,
    /// Last used sampler bank.
    pub sampler_bank: String,
    /// Show the sampler bar above the library.
    pub sampler_bar: bool,
    /// Number of decks shown and used: 2 or 4.
    pub deck_count: u8,
    /// Automix settings.
    pub automix: crate::automix::AutomixConfig,
    /// Extra sample folders (the default `<data>/samples` is always used).
    pub sample_folders: Vec<PathBuf>,
    /// Run the built-in MCP server (localhost only).
    pub mcp_enabled: bool,
    /// TCP port of the MCP server.
    pub mcp_port: u16,
    /// Show the beatgrid in the waveforms (all decks; the GRID pad mode
    /// always shows it).
    pub show_grid: bool,
    /// Look of the waveforms.
    pub waveform_style: crate::ui::wave_style::WaveformStyle,
    /// Show keys as Camelot (true) or classic notation (false).
    pub camelot: bool,
    /// Interface language; None = follow the operating system.
    pub language: Option<crate::i18n::Lang>,
    /// Holding and dragging the big waveform of a playing deck scratches
    /// (off: dragging always seeks).
    pub mouse_scratch: bool,
    /// Length of BRAKE / SPINBACK (beats if `brake_in_beats`, else seconds).
    pub brake_len: f32,
    /// `brake_len` counts beats.
    pub brake_in_beats: bool,
    /// Channel effect of the channel knobs (id, e.g. "filter", "dub_echo").
    pub channel_fx: String,
    /// EQ model of all channels (id: "isolator", "classic", "two_band").
    pub eq_model: String,
    /// Mix Point Link runs the transition like Automix (faders and EQ
    /// automated); off: only the synced start.
    pub link_transition: bool,
    /// Columns of the track table (shown, in order, with widths).
    pub browser_columns: Vec<crate::ui::columns::ColumnCfg>,
    /// The tag editor also writes into the audio files (off: library only).
    pub write_tags: bool,
    /// Last chosen import mode: 0 collection only, 1 folder view, 2 mirror as crates.
    pub import_mode: u8,
    /// The analysis sets hot cues on phrase borders (only empty slots).
    pub phrase_cues: bool,
    /// Audio devices whose suggested setup (built-in controller sound card)
    /// the user declined.
    pub audio_offer_declined: Vec<String>,
    /// Live broadcast servers and options.
    pub broadcast: crate::broadcast::profiles::BroadcastConfig,
    /// What to do with cue changes when leaving the sandbox.
    pub sandbox_keep: crate::sandbox_app::KeepCues,
}

impl AppConfig {
    /// Last chosen import mode.
    pub fn import_mode(&self) -> crate::library_windows::ImportMode {
        use crate::library_windows::ImportMode as M;
        match self.import_mode {
            0 => M::Collection,
            2 => M::Mirror,
            _ => M::FolderView,
        }
    }

    /// Remember the import mode.
    pub fn set_import_mode(&mut self, m: crate::library_windows::ImportMode) {
        use crate::library_windows::ImportMode as M;
        self.import_mode = match m {
            M::Collection => 0,
            M::FolderView => 1,
            M::Mirror => 2,
        };
    }
}

/// Brake lengths offered in the UI: (length, in beats).
pub const BRAKE_CHOICES: [(f32, bool); 7] = [
    (1.0, true),
    (2.0, true),
    (4.0, true),
    (0.5, false),
    (1.0, false),
    (2.0, false),
    (4.0, false),
];

/// Label of a brake length ("1 Beat", "2 s").
pub fn brake_label(len: f32, beats: bool) -> String {
    let n = if len.fract() == 0.0 {
        format!("{len:.0}")
    } else {
        format!("{len}")
    };
    if beats {
        if len == 1.0 {
            "1 Beat".to_string()
        } else {
            format!("{n} Beats")
        }
    } else {
        format!(
            "{} s",
            n.replace('.', if crate::i18n::is_en() { "." } else { "," })
        )
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            audio: AudioConfig::default(),
            pitch_range: 0.08,
            keylock_default: false,
            quantize: true,
            bpm_min: 75.0,
            crossfader_curve: 0.5,
            shortcuts: default_shortcuts(),
            midi_device: None,
            midi_base_light: Default::default(),
            sync: Default::default(),
            hid: Default::default(),
            upnp: Default::default(),
            record_format: RecordFormat::Wav,
            record_dir: None,
            ui_zoom: 1.0,
            waveform_seconds: 8.0,
            watch_folders: true,
            camelot: true,
            language: None,
            waveform_style: Default::default(),
            show_grid: true,
            mcp_enabled: false,
            auto_stems: true,
            auto_gain: true,
            keylock_hq: true,
            auto_gain_target: -11.0,
            stem_model: None,
            stem_model_live: false,
            save_stems: true,
            reset_stems_on_load: true,
            reset_key_on_load: true,
            key_sync_target: analysis::KeySyncTarget::Harmonic,
            sampler_bank: "Default".into(),
            sampler_bar: false,
            deck_count: 2,
            automix: Default::default(),
            sample_folders: Vec::new(),
            timecode: Default::default(),
            mcp_port: crate::mcp::DEFAULT_PORT,
            mouse_scratch: true,
            brake_len: 1.0,
            brake_in_beats: false,
            channel_fx: "filter".into(),
            eq_model: "isolator".into(),
            link_transition: false,
            browser_columns: crate::ui::columns::default_columns(),
            write_tags: false,
            import_mode: 1,
            phrase_cues: false,
            audio_offer_declined: Vec::new(),
            broadcast: Default::default(),
            sandbox_keep: Default::default(),
        }
    }
}

/// Product name shown in the UI, window title, logs and folder names.
pub const APP_NAME: &str = "CrateDeck";
/// Lower-case id (binary, log file, MCP server name, thread names).
pub const APP_ID: &str = "cratedeck";

/// Directory for settings and MIDI mappings.
pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(APP_NAME)
}

/// Directory for the library database, logs and demo tracks.
pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(APP_NAME)
}

/// Default recordings folder.
pub fn default_record_dir() -> PathBuf {
    dirs::audio_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("{APP_NAME} Aufnahmen"))
}

impl AppConfig {
    fn path() -> PathBuf {
        config_dir().join("config.toml")
    }

    /// Load settings (defaults if missing or broken).
    pub fn load() -> Self {
        let path = Self::path();
        let mut cfg: AppConfig = match std::fs::read_to_string(&path) {
            Ok(t) => match toml::from_str(&t) {
                Ok(c) => c,
                Err(e) => {
                    // Never lose settings silently: keep the unreadable file.
                    let keep = path.with_file_name("config-unreadable.toml");
                    let _ = std::fs::copy(&path, &keep);
                    tracing::error!(
                        "Einstellungen nicht lesbar ({e}) – Standardwerte, Kopie in {}",
                        keep.display()
                    );
                    AppConfig::default()
                }
            },
            Err(_) => AppConfig::default(),
        };
        // Add shortcuts introduced by newer versions.
        for (k, v) in default_shortcuts() {
            cfg.shortcuts.entry(k).or_insert(v);
        }
        cfg
    }

    /// Save settings.
    pub fn save(&self) {
        let p = Self::path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        match toml::to_string_pretty(self) {
            Ok(t) => {
                if let Err(e) = std::fs::write(&p, t) {
                    tracing::warn!("Einstellungen konnten nicht gespeichert werden: {e}");
                }
            }
            Err(e) => tracing::warn!("Einstellungen: {e}"),
        }
    }
}

impl AppConfig {
    /// Decks in use (2 or 4).
    pub fn decks(&self) -> usize {
        if self.deck_count >= 4 {
            4.min(core_audio::NUM_DECKS)
        } else {
            2
        }
    }
}

#[cfg(test)]
mod deck_count_tests {
    use super::*;

    /// Settings written by the real code of 0.3.0 / 0.4.0 (two decks).
    fn check_old(text: &str) {
        let c: AppConfig = toml::from_str(text).expect("old settings parse (nothing falls back)");
        assert!((c.pitch_range - 0.16).abs() < 1e-6);
        assert!(c.keylock_default);
        assert_eq!(c.bpm_min, 85.0);
        assert_eq!(c.midi_device.as_deref(), Some("Fixture Controller"));
        assert_eq!(c.record_dir, Some(PathBuf::from("D:/Aufnahmen")));
        assert_eq!(c.ui_zoom, 1.25);
        assert_eq!(c.waveform_seconds, 12.0);
        assert_eq!(c.auto_gain_target, -9.0);
        assert!(!c.camelot);
        assert!(c.mcp_enabled);
        assert_eq!(c.mcp_port, 4711);
        assert_eq!(c.language, Some(crate::i18n::Lang::En));
        assert_eq!(
            c.waveform_style,
            crate::ui::wave_style::WaveformStyle::Spectral
        );
        assert_eq!(
            c.shortcuts.get("deck1.play").map(String::as_str),
            Some("Space")
        );
        assert_eq!(c.audio.buffer_frames, Some(256));
        // Timecode of two decks: kept, decks C/D get their defaults.
        assert!(c.timecode.enabled && c.timecode.rpm45);
        assert_eq!(c.timecode.channels, [Some(0), Some(2), Some(4), Some(6)]);
        assert_eq!(c.timecode.invert, [false; 4]);
        // Newer settings have their defaults.
        assert_eq!(c.decks(), 2);
        assert_eq!(c.automix, crate::automix::AutomixConfig::default());
        // And it can be written again and read back.
        let again: AppConfig = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!(again.timecode, c.timecode);
    }

    #[test]
    fn settings_from_0_3_0_load_without_loss() {
        check_old(include_str!("../tests/fixtures/v0.3.0/config.toml"));
    }

    #[test]
    fn settings_from_0_4_0_load_without_loss() {
        check_old(include_str!("../tests/fixtures/v0.4.0/config.toml"));
    }

    #[test]
    fn a_timecode_channel_switched_off_can_be_saved() {
        let mut c = AppConfig::default();
        c.timecode.channels[1] = None;
        let text = toml::to_string_pretty(&c).expect("saves (no none in TOML arrays)");
        let back: AppConfig = toml::from_str(&text).unwrap();
        assert_eq!(back.timecode.channels, [Some(0), None, Some(4), Some(6)]);
    }

    #[test]
    fn timecode_modes_and_input_uses_survive_a_restart_and_old_files_load() {
        let mut c = AppConfig::default();
        assert_eq!(c.timecode.modes, [1; 4], "relative by default");
        c.timecode.modes = [0, 1, 2, 0];
        c.timecode.sources = [0, 1, 0, 0];
        c.timecode.mic_channel = Some(5);
        c.timecode.rpm45 = true;
        let back: AppConfig = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!(back.timecode.modes, [0, 1, 2, 0]);
        assert_eq!(back.timecode.sources, [0, 1, 0, 0]);
        assert_eq!(back.timecode.mic_channel, Some(5));
        assert!(back.timecode.rpm45);
        // A file from before has neither: the defaults.
        let old: AppConfig =
            toml::from_str("[timecode]\nenabled = true\nchannels = [0, 2]\n").unwrap();
        assert_eq!(old.timecode.modes, [1; 4]);
        assert_eq!(old.timecode.sources, [0; 4]);
        assert_eq!(old.timecode.channels[..2], [Some(0), Some(2)]);
    }

    #[test]
    fn an_old_file_with_airplay_settings_loads_and_the_fields_are_ignored() {
        let old = r#"
bpm_min = 80.0

[airplay]
selected = ["AA:BB"]
mode = "Only"
latency_secs = 3.0
force_airplay1 = ["AA:BB"]

[airplay.names]
"AA:BB" = "Küche"

[upnp]
selected = ["uuid:RINCON_A"]
display_delay_secs = 7.0
"#;
        let c: AppConfig = toml::from_str(old).expect("loads without the AirPlay code");
        assert_eq!(c.bpm_min, 80.0);
        assert_eq!(c.upnp.selected, ["uuid:RINCON_A"]);
        assert_eq!(c.upnp.display_delay_secs, 7.0);
        assert_eq!(
            c.upnp.mode,
            Mode::Extra,
            "the old AirPlay mode is not carried over"
        );
        // Saved again, the AirPlay table is gone.
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(!text.contains("airplay"), "{text}");
    }

    #[test]
    fn the_stream_server_settings_survive_a_restart() {
        let mut c = AppConfig::default();
        c.upnp.interface = Some("192.168.1.5".into());
        c.upnp.port = 8123;
        c.upnp.serve_always = true;
        c.upnp.mode = Mode::Only;
        let back: AppConfig = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!(back.upnp, c.upnp);
    }

    #[test]
    fn the_grid_toggle_survives_a_restart() {
        assert!(AppConfig::default().show_grid, "on by default");
        let c = AppConfig {
            show_grid: false,
            ..Default::default()
        };
        let back: AppConfig = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert!(!back.show_grid);
        // Settings from before the toggle: on.
        let old: AppConfig = toml::from_str("ui_zoom = 1.0").unwrap();
        assert!(old.show_grid);
    }

    #[test]
    fn old_config_without_deck_count_uses_two_decks() {
        let old = "pitch_range = 0.08\nquantize = true\nui_zoom = 1.0\n";
        let c: AppConfig = toml::from_str(old).unwrap();
        assert_eq!(c.deck_count, 2);
        assert_eq!(c.decks(), 2);
        let four: AppConfig = toml::from_str("deck_count = 4\n").unwrap();
        assert_eq!(four.decks(), 4);
    }
}

/// Where the master goes besides the stream: the sound card plays it too, or
/// only the headphones (network only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    /// The sound card plays the master too.
    #[default]
    Extra,
    /// Only the network: the sound card gets just the headphones.
    Only,
}

/// Settings of the network speakers (Sonos, UPnP / DLNA) and of the local
/// stream server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpnpConfig {
    /// Chosen speakers (UPnP ids; a Sonos group by its coordinator).
    pub selected: Vec<String>,
    /// Names of chosen speakers (shown while they are not found).
    pub names: std::collections::BTreeMap<String, String>,
    /// Volume per speaker or room 0..1.
    pub volumes: std::collections::BTreeMap<String, f32>,
    /// The delay shown for these speakers in seconds (display only).
    pub display_delay_secs: f32,
    /// Also or only (network only: the sound card plays just the headphones).
    pub mode: Mode,
    /// Offer the stream even when no speaker is chosen (for another player).
    pub serve_always: bool,
    /// Network interface (its address) the server listens on; `None` = the
    /// one each speaker is reached on.
    pub interface: Option<String>,
    /// Port of the stream server (0 = a free one).
    pub port: u16,
}

impl Default for UpnpConfig {
    fn default() -> Self {
        Self {
            selected: Vec::new(),
            names: Default::default(),
            volumes: Default::default(),
            display_delay_secs: 6.0,
            mode: Mode::Extra,
            serve_always: false,
            interface: None,
            port: 0,
        }
    }
}

/// Settings of the HID controllers (Native Instruments Traktor Kontrol and
/// others that speak HID instead of MIDI).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HidConfig {
    /// Look for HID controllers and run their mappings.
    pub enabled: bool,
    /// Mapping chosen by hand for devices no mapping recognises:
    /// `"vvvv:pppp"` (hex) → file name of the `*.hid.xml`.
    pub manual: std::collections::BTreeMap<String, String>,
}

impl Default for HidConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            manual: Default::default(),
        }
    }
}

/// Settings for sharing tempo and bars with other programs and devices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncConfig {
    /// MIDI Clock out is on.
    pub clock_enabled: bool,
    /// MIDI outputs the clock goes to.
    pub clock_ports: Vec<String>,
    /// Shift of the clock in ms (also negative), on top of the latency of
    /// the audio device.
    pub clock_latency_ms: f64,
    /// Send a Song Position Pointer before Start.
    pub clock_song_position: bool,
    /// Ableton Link is on.
    pub link_enabled: bool,
    /// Beats of one phase (bar) in the session.
    pub link_quantum: f64,
    /// Share Start and Stop with the session.
    pub link_start_stop: bool,
    /// Link is the master: decks follow its tempo and phase.
    pub link_as_master: bool,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            clock_enabled: false,
            clock_ports: Vec::new(),
            clock_latency_ms: 0.0,
            clock_song_position: false,
            link_enabled: false,
            link_quantum: 4.0,
            link_start_stop: false,
            link_as_master: false,
        }
    }
}
