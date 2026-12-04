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
    /// Look of the waveforms.
    pub waveform_style: crate::ui::wave_style::WaveformStyle,
    /// Show keys as Camelot (true) or classic notation (false).
    pub camelot: bool,
    /// Interface language; None = follow the operating system.
    pub language: Option<crate::i18n::Lang>,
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
            record_format: RecordFormat::Wav,
            record_dir: None,
            ui_zoom: 1.0,
            waveform_seconds: 8.0,
            watch_folders: true,
            camelot: true,
            language: None,
            waveform_style: Default::default(),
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
        let mut cfg: AppConfig = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default();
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
