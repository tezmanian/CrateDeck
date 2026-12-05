//! Data model of the music library.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Library-wide unique track id.
pub type TrackId = u64;

/// Number of hot cues per track.
pub const HOT_CUES: usize = 8;

/// Default Automix transition length in beats.
pub const DEFAULT_MIX_BEATS: u32 = 32;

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
    /// First and last audible moment in seconds (from the analysis).
    pub audible: Option<(f64, f64)>,
    /// Mix-in for Automix in seconds (automatic or set by hand).
    pub mix_in: Option<f64>,
    /// Mix-out for Automix in seconds (automatic or set by hand).
    pub mix_out: Option<f64>,
    /// The mix-in was set by hand (the analysis never overwrites it).
    pub mix_in_manual: bool,
    /// The mix-out was set by hand (the analysis never overwrites it).
    pub mix_out_manual: bool,
    /// Variable beatgrid (markers, tempo changes inside the track). Empty =
    /// constant grid from `bpm` and `grid_offset` (which are kept for older
    /// versions, display and sorting: main tempo and first downbeat).
    pub grid: Vec<analysis::grid::GridMarker>,
    /// Variable grid found by our own analysis (for "reset"); empty when the
    /// analysis found a constant tempo.
    pub auto_markers: Vec<analysis::grid::GridMarker>,
    /// Release year (0 = unknown).
    pub year: u32,
    /// Track colour as 0xRRGGBB (None = no colour).
    pub color: Option<u32>,
    /// File format ("MP3", "FLAC", …).
    pub file_format: String,
    /// Audio bitrate in kbit/s (0 = unknown).
    pub bitrate: u32,
    /// Phrases from the analysis (intro, build-up, main, break, outro).
    pub phrases: Vec<analysis::phrases::Phrase>,
    /// Regions with vocals `(start, end)` from the vocal stem; `None` =
    /// not known (no stems yet).
    pub vocals: Option<Vec<(f64, f64)>>,
    /// Small overview waveform (peaks 0..255) for the preview player.
    pub overview: Vec<u8>,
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

    /// The beatgrid of the track (empty without a tempo).
    pub fn beat_grid(&self) -> analysis::grid::BeatGrid {
        if self.grid.len() > 1 {
            analysis::grid::BeatGrid::from_markers(self.grid.clone())
        } else if self.bpm > 0.0 {
            analysis::grid::BeatGrid::constant(self.bpm, self.grid_offset)
        } else {
            analysis::grid::BeatGrid::default()
        }
    }

    /// Store a beatgrid: a variable one keeps its markers, `bpm` and
    /// `grid_offset` become its main tempo and first downbeat.
    pub fn set_beat_grid(&mut self, g: &analysis::grid::BeatGrid) {
        if g.is_empty() {
            return;
        }
        self.bpm = g.main_bpm_over(self.duration);
        self.grid_offset = g.first_downbeat();
        self.grid = if g.is_variable() {
            g.markers.clone()
        } else {
            Vec::new()
        };
    }

    /// Does the tempo change inside the track?
    pub fn tempo_variable(&self) -> bool {
        self.grid.len() > 1
    }

    /// Mix-in and mix-out for a transition of `beats` beats. Points set
    /// by hand win; the others come from the audible range and the current
    /// beatgrid (so a corrected grid moves them along).
    pub fn mix_points(&self, beats: u32) -> (f64, f64) {
        let audible = self.audible.unwrap_or((0.0, self.duration.max(0.0)));
        let grid_auto = analysis::mixpoints::mix_points_grid(&self.beat_grid(), audible, beats)
            .unwrap_or((audible.0, (audible.1 - 30.0).max(audible.0)));
        // Phrases known: mix in at the end of the intro, out at the start
        // of the outro.
        let (pi, po) = analysis::phrases::mix_suggestion(&self.phrases);
        let ai = pi.unwrap_or(grid_auto.0);
        let auto = (ai, po.filter(|o| *o > ai).unwrap_or(grid_auto.1));
        let i = match (self.mix_in_manual, self.mix_in) {
            (true, Some(v)) => v,
            _ => auto.0,
        };
        let o = match (self.mix_out_manual, self.mix_out) {
            (true, Some(v)) => v,
            _ => auto.1,
        };
        (i, o.max(i))
    }

    /// Store the automatic mix points for `beats` (manual ones stay).
    pub fn refresh_mix_points(&mut self, beats: u32) {
        let (i, o) = self.mix_points(beats);
        if !self.mix_in_manual {
            self.mix_in = Some(i);
        }
        if !self.mix_out_manual {
            self.mix_out = Some(o);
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ListKind {
    /// Ordered playlist (a track may appear several times).
    #[default]
    Playlist,
    /// Crate: an unordered set of tracks.
    Crate,
}

/// A playlist or crate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TrackList {
    /// Unique id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Playlist or crate.
    pub kind: ListKind,
    /// Track ids.
    pub tracks: Vec<TrackId>,
    /// Playlist folder it is in (None = top level).
    #[serde(default)]
    pub folder: Option<u64>,
    /// Crate mirrored from a music folder: new files there are added.
    #[serde(default)]
    pub linked: Option<PathBuf>,
}

/// A folder of playlists, crates and smart playlists (nestable).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ListFolder {
    /// Unique id (same id space as lists).
    pub id: u64,
    /// Name.
    pub name: String,
    /// Parent folder (None = top level).
    pub parent: Option<u64>,
    /// Position among its siblings.
    pub sort: i64,
}

/// A smart playlist: rules in the search syntax, updated automatically.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SmartList {
    /// Unique id (same id space as lists).
    pub id: u64,
    /// Name.
    pub name: String,
    /// Playlist folder (None = top level).
    pub folder: Option<u64>,
    /// Rules, e.g. `genre:techno bpm:126-132 rating:>=3`.
    pub rules: String,
    /// Any rule is enough (else all must match).
    pub match_any: bool,
    /// Sort column.
    pub sort: Option<SortColumn>,
    /// Ascending.
    pub ascending: bool,
    /// At most this many tracks (0 = all).
    pub limit: usize,
}

/// The drive a music folder is on (for drives that come and go).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct VolumeRecord {
    /// The music folder as last seen.
    pub root: PathBuf,
    /// Id of the drive (volume serial / UUID).
    pub volume_id: String,
    /// Name of the drive.
    pub label: String,
    /// Path of the folder inside the drive (from its mount point).
    pub relative: PathBuf,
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
    /// Release year.
    Year,
    /// Rating.
    Rating,
    /// Last played.
    LastPlayed,
    /// Loudness.
    Loudness,
    /// Bitrate.
    Bitrate,
    /// Comment.
    Comment,
    /// Track colour.
    Color,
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
