//! Data model of the music library.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Library-wide unique track id.
pub type TrackId = u64;

/// Number of hot cues per track.
pub const HOT_CUES: usize = 8;

/// Default hot cue colours (RGB), one per pad.
pub const HOT_CUE_COLORS: [u32; HOT_CUES] = [
    0xE5_3935, // red
    0xFB_8C00, // orange
    0xFD_D835, // yellow
    0x43_A047, // green
    0x00_ACC1, // cyan
    0x1E_88E5, // blue
    0x8E_24AA, // purple
    0xD8_1B60, // pink
];

/// A stored hot cue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HotCue {
    /// Position in seconds.
    pub position: f64,
    /// Colour as 0xRRGGBB.
    pub color: u32,
    /// Optional label.
    #[serde(default)]
    pub label: String,
}

/// A track in the collection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Track {
    /// Unique id.
    pub id: TrackId,
    /// Absolute path of the audio file.
    pub path: PathBuf,
    /// Title (falls back to the file name).
    pub title: String,
    /// Artist.
    pub artist: String,
    /// Album.
    pub album: String,
    /// Genre.
    pub genre: String,
    /// Comment.
    pub comment: String,
    /// Tempo in BPM (0 = unknown).
    pub bpm: f64,
    /// Key in Camelot notation (`"8A"`), empty if unknown.
    pub key: String,
    /// Duration in seconds.
    pub duration: f64,
    /// First beat of the beatgrid in seconds.
    pub grid_offset: f64,
    /// Main cue point in seconds.
    pub cue_point: f64,
    /// Hot cues.
    pub hot_cues: [Option<HotCue>; HOT_CUES],
    /// BPM/key/grid come from our own analysis.
    pub analyzed: bool,
    /// Unix time (seconds) when the track was added.
    pub added: u64,
    /// How often the track was played.
    pub play_count: u32,
    /// Unix time of the last play.
    pub last_played: Option<u64>,
    /// File size in bytes (change detection).
    pub file_size: u64,
    /// Rating 0..5.
    pub rating: u8,
    /// Separated stems are stored in the stem cache.
    pub stems_cached: bool,
    /// Separator that produced the cached stems ("KI: …" or "CrateDeck DSP").
    pub stems_source: String,
    /// Integrated loudness (EBU R128) in LUFS for Auto-Gain.
    pub loudness: Option<f64>,
    /// Where BPM and beatgrid come from.
    pub grid_source: GridSource,
    /// Grid protected against analysis / import (set by manual edits).
    pub grid_locked: bool,
    /// Result of our own analysis (tempo, downbeat), kept for "reset".
    pub auto_grid: Option<(f64, f64)>,
    /// Lower-cased search text (not stored).
    #[serde(skip)]
    pub search_text: String,
}

impl Track {
    /// Rebuild the lower-case search text.
    pub fn update_search_text(&mut self) {
        let file = self
            .path
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        let bpm = if self.bpm > 0.0 {
            format!("{:.0}", self.bpm)
        } else {
            String::new()
        };
        self.search_text = format!(
            "{} {} {} {} {} {} {} {}",
            self.title, self.artist, self.album, self.genre, self.key, bpm, self.comment, file
        )
        .to_lowercase();
    }

    /// "Artist – Title" for displays.
    pub fn display_name(&self) -> String {
        if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} – {}", self.artist, self.title)
        }
    }

    /// Hot cue positions only.
    pub fn hot_cue_positions(&self) -> [Option<f64>; HOT_CUES] {
        std::array::from_fn(|i| self.hot_cues[i].as_ref().map(|h| h.position))
    }
}

/// Origin of a track's BPM and beatgrid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GridSource {
    /// Own automatic analysis (or not analysed yet).
    #[default]
    Auto,
    /// Taken over from Rekordbox / Traktor.
    Imported,
    /// Corrected by hand.
    Manual,
}

impl Track {
    /// May the background analysis replace BPM and grid?
    pub fn grid_follows_analysis(&self) -> bool {
        !self.grid_locked && self.grid_source == GridSource::Auto
    }
}

/// Kind of a track list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ListKind {
    /// Ordered playlist (a track may appear several times).
    Playlist,
    /// Crate: an unordered set of tracks.
    Crate,
}

/// A playlist or crate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackList {
    /// Unique id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Playlist or crate.
    pub kind: ListKind,
    /// Track ids.
    pub tracks: Vec<TrackId>,
}

/// One entry of the play history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Unix time in milliseconds.
    pub played_at_ms: u64,
    /// The track.
    pub track: TrackId,
}

/// Columns the track table can be sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortColumn {
    /// Position in the current list (playlists) / insertion order.
    Index,
    /// Title.
    Title,
    /// Artist.
    Artist,
    /// Album.
    Album,
    /// Genre.
    Genre,
    /// BPM.
    Bpm,
    /// Camelot key.
    Key,
    /// Duration.
    Duration,
    /// Date added.
    Added,
    /// Play count.
    Plays,
}

/// Current time as unix seconds.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Current time as unix milliseconds.
pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
