//! # library
//!
//! CrateDeck's music collection: persistent storage, folder import, instant
//! search, sorting, playlists, crates and play history.
//!
//! ## Storage
//! The collection is stored in SQLite (`library.sqlite`, see [`sqlite`] for
//! the schema): real tables for tracks, hot cues, grid markers, lists, list
//! entries, history, folders and settings, readable with standard tools.
//! At start everything is loaded into memory; all queries (search, sort,
//! filters) run on that in-memory index, which keeps searching 50 000+
//! tracks instant. Changes go to a background writer ([`writer`]) so the GUI
//! thread never waits for the disk.
//!
//! Libraries of older versions (`library.redb`) are taken over once at
//! start ([`legacy::migrate`]); the old file stays as `library.redb.bak`.

pub mod backup;
pub mod dupes;
pub mod export;
pub mod external;
pub mod extras;
pub mod formats;
pub mod legacy;
pub mod model;
pub mod organize;
pub mod relink;
pub mod scan;
pub mod search;
pub mod sessions;
pub mod sqlite;
pub mod store;
pub mod tags;
pub mod volumes;
mod writer;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{de::DeserializeOwned, Serialize};

pub use model::*;

use store::{Loaded, Store, WriteOp};

// The tests write old redb files directly.
#[cfg(test)]
use legacy::TRACKS;
#[cfg(test)]
use redb::Database;

/// Library errors.
#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    /// Database error.
    #[error("Datenbankfehler: {0}")]
    Db(String),
    /// Serialisation error.
    #[error("Datenformat: {0}")]
    Serde(#[from] serde_json::Error),
}

/// Result type of this crate.
pub type Result<T> = std::result::Result<T, LibraryError>;

/// Which tracks a view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// The whole collection.
    Collection,
    /// A playlist or crate.
    List(u64),
    /// The play history.
    History,
    /// A smart playlist.
    Smart(u64),
    /// A music folder of the folder view (key, with sub folders).
    Folder(u64, bool),
    /// A session of the play history (start time in ms).
    Session(u64),
}

/// Something about the storage the user should know.
#[derive(Debug, Clone, PartialEq)]
pub enum StorageNotice {
    /// The old library could not be taken over; CrateDeck works with the
    /// old file and tries again at the next start.
    TakeoverFailed(String),
    /// The database was written by a newer CrateDeck (schema version): it is
    /// only read, changes are not saved.
    NewerSchema(i64),
}

/// The music library.
pub struct Library {
    writer: Option<writer::Writer>,
    /// SQLite file of the library (`None`: in memory or old redb file).
    path: Option<PathBuf>,
    tracks: Vec<Track>,
    index: HashMap<TrackId, usize>,
    by_path: HashMap<PathBuf, TrackId>,
    lists: Vec<TrackList>,
    history: Vec<HistoryEntry>,
    settings: Mutex<HashMap<String, String>>,
    next_id: u64,
    /// Folders imported by the user (watched for new files).
    pub folders: Vec<PathBuf>,
    revision: u64,
    /// Transition length (beats) used for the stored automatic mix points.
    pub mix_beats: u32,
    notice: Option<StorageNotice>,
    migration: Option<legacy::MigrationReport>,
    list_folders: Vec<ListFolder>,
    smart: Vec<SmartList>,
    history_breaks: Vec<u64>,
    volumes: Vec<VolumeRecord>,
    tree_cache: Mutex<Option<(u64, Vec<organize::FolderNode>)>>,
    /// Changes collected to be written in one transaction.
    batch: Mutex<Option<Vec<WriteOp>>>,
    folder_keys: Mutex<HashMap<u64, PathBuf>>,
}

impl Library {
    /// An empty, purely in-memory library (tests, demo, fallback).
    pub fn in_memory() -> Self {
        Self {
            writer: None,
            path: None,
            tracks: Vec::new(),
            index: HashMap::new(),
            by_path: HashMap::new(),
            lists: Vec::new(),
            history: Vec::new(),
            settings: Mutex::new(HashMap::new()),
            next_id: 1,
            folders: Vec::new(),
            revision: 0,
            mix_beats: DEFAULT_MIX_BEATS,
            notice: None,
            migration: None,
            list_folders: Vec::new(),
            smart: Vec::new(),
            history_breaks: Vec::new(),
            volumes: Vec::new(),
            tree_cache: Mutex::new(None),
            batch: Mutex::new(None),
            folder_keys: Mutex::new(HashMap::new()),
        }
    }

    /// The SQLite file of a library location (`library.redb` and
    /// `library.sqlite` both name the same library).
    pub fn sqlite_path(path: &Path) -> PathBuf {
        path.with_extension("sqlite")
    }

    /// Will opening `path` take an old redb library over first?
    pub fn needs_takeover(path: &Path) -> bool {
        !Self::sqlite_path(path).exists() && path.with_extension("redb").exists()
    }

    /// Open (or create) the library. `path` names the location
    /// (`…/library.sqlite`; `…/library.redb` works the same). An old redb
    /// library there is taken over first.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_progress(path, &|_| {})
    }

    /// [`Library::open`] with a progress callback (0..1) for the takeover.
    pub fn open_with_progress(path: &Path, progress: &dyn Fn(f32)) -> Result<Self> {
        let sqlite = Self::sqlite_path(path);
        let redb = path.with_extension("redb");
        if !sqlite.exists() && redb.exists() {
            match legacy::migrate(&redb, &sqlite, progress) {
                Ok(report) => {
                    tracing::info!(
                        "Bibliothek nach SQLite übernommen: {:?}, {} unlesbare Einträge aufgehoben, {} ms",
                        report.counts,
                        report.unreadable,
                        report.millis
                    );
                    let mut bak = redb.with_extension("redb.bak");
                    if bak.exists() {
                        bak = redb.with_extension(format!("redb.bak-{}", now_secs()));
                    }
                    if let Err(e) = std::fs::rename(&redb, &bak) {
                        tracing::warn!("Alte Bibliothek nicht umbenannt: {e}");
                    }
                    let mut lib = Self::open_sqlite(&sqlite)?;
                    lib.migration = Some(report);
                    return Ok(lib);
                }
                Err(e) => {
                    tracing::error!(
                        "Übernahme der alten Bibliothek fehlgeschlagen, arbeite mit {}: {e}",
                        redb.display()
                    );
                    let store = legacy::RedbStore::open(&redb)?;
                    let mut lib = Self::from_store(Box::new(store), None)?;
                    lib.notice = Some(StorageNotice::TakeoverFailed(e.to_string()));
                    return Ok(lib);
                }
            }
        }
        Self::open_sqlite(&sqlite)
    }

    fn open_sqlite(path: &Path) -> Result<Self> {
        let store = sqlite::SqliteStore::open(path)?;
        let newer = store.newer_schema;
        let mut lib = Self::from_store(Box::new(store), Some(path.to_path_buf()))?;
        if let Some(v) = newer {
            tracing::warn!("Bibliothek von einer neueren Version (Schema {v}): nur Lesen");
            // Nothing is ever written to it.
            lib.writer = None;
            lib.notice = Some(StorageNotice::NewerSchema(v));
        }
        Ok(lib)
    }

    fn from_store(mut store: Box<dyn Store>, path: Option<PathBuf>) -> Result<Self> {
        let loaded: Loaded = store.load()?;
        let mut lib = Self::in_memory();
        for mut t in loaded.tracks {
            t.update_search_text();
            lib.insert_mem(t);
        }
        lib.lists = loaded.lists;
        lib.lists.sort_by_key(|l| l.id);
        lib.history = loaded.history;
        lib.folders = loaded.folders;
        lib.settings = Mutex::new(loaded.settings);
        lib.list_folders = loaded.list_folders;
        lib.smart = loaded.smart;
        lib.history_breaks = loaded.history_breaks;
        lib.volumes = loaded.volumes;
        lib.next_id = lib
            .tracks
            .iter()
            .map(|t| t.id)
            .chain(lib.lists.iter().map(|l| l.id))
            .chain(lib.list_folders.iter().map(|l| l.id))
            .chain(lib.smart.iter().map(|l| l.id))
            .max()
            .unwrap_or(0)
            + 1;
        lib.writer = Some(writer::Writer::start(store));
        lib.path = path;
        Ok(lib)
    }

    /// Hand a change to the background writer.
    fn write(&self, op: WriteOp) {
        if let Ok(mut b) = self.batch.lock() {
            if let Some(ops) = b.as_mut() {
                ops.push(op);
                return;
            }
        }
        if let Some(w) = &self.writer {
            w.send(op);
        }
    }

    /// Wait until every change so far is written.
    pub fn flush(&self) {
        if let Some(w) = &self.writer {
            w.flush();
        }
    }

    /// The SQLite file (None: in memory, or still the old redb file).
    pub fn storage_path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// A storage problem to show (takeover failed, newer database).
    pub fn notice(&self) -> Option<&StorageNotice> {
        self.notice.as_ref()
    }

    /// Result of the takeover of an old library at this start.
    pub fn takeover_report(&self) -> Option<&legacy::MigrationReport> {
        self.migration.as_ref()
    }

    /// The last error of the background writer (cleared when read).
    pub fn take_write_error(&self) -> Option<String> {
        self.writer
            .as_ref()
            .and_then(|w| w.error.lock().ok().and_then(|mut g| g.take()))
    }

    /// Start a consistent copy to `to` without waiting (the writer thread
    /// makes it after the queued changes); the result arrives on the channel.
    pub fn backup_async(&self, to: &Path) -> std::sync::mpsc::Receiver<Result<()>> {
        match (&self.writer, &self.path) {
            (Some(w), Some(_)) => w.backup_async(to.to_path_buf()),
            _ => {
                let (tx, rx) = std::sync::mpsc::channel();
                let _ = tx.send(Err(LibraryError::Db(
                    "Keine SQLite-Bibliothek zum Sichern".into(),
                )));
                rx
            }
        }
    }

    /// Write a consistent copy of the database to `to` (SQLite only).
    pub fn backup_to(&self, to: &Path) -> Result<()> {
        match (&self.writer, &self.path) {
            (Some(w), Some(_)) => w.backup(to.to_path_buf()),
            _ => Err(LibraryError::Db(
                "Keine SQLite-Bibliothek zum Sichern".into(),
            )),
        }
    }

    fn insert_mem(&mut self, t: Track) {
        self.by_path.insert(t.path.clone(), t.id);
        if let Some(&i) = self.index.get(&t.id) {
            self.tracks[i] = t;
        } else {
            self.index.insert(t.id, self.tracks.len());
            self.tracks.push(t);
        }
        self.revision += 1;
    }

    /// Read a value stored with [`Library::set_setting`].
    pub fn setting<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let s = self.settings.lock().ok()?.get(key).cloned()?;
        serde_json::from_str(&s).ok()
    }

    /// Store an arbitrary setting in the database.
    pub fn set_setting<T: Serialize>(&self, key: &str, v: &T) -> Result<()> {
        let json = serde_json::to_string(v)?;
        if let Ok(mut m) = self.settings.lock() {
            m.insert(key.to_string(), json.clone());
        }
        self.write(WriteOp::SetSetting(key.to_string(), json));
        Ok(())
    }

    /// Changes whenever tracks are added or modified (for view caching).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Number of tracks.
    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    /// Is the collection empty?
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// All tracks.
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// Look up a track.
    pub fn get(&self, id: TrackId) -> Option<&Track> {
        self.index.get(&id).map(|&i| &self.tracks[i])
    }

    /// Look up a track by file path.
    pub fn find_by_path(&self, p: &Path) -> Option<&Track> {
        self.by_path.get(p).and_then(|id| self.get(*id))
    }

    /// Add scanned tracks (from [`scan`]); already known paths are skipped.
    /// Returns the ids of the new tracks.
    pub fn add_scanned(&mut self, scanned: Vec<Track>) -> Result<Vec<TrackId>> {
        let mut new = Vec::new();
        for mut t in scanned {
            if self.by_path.contains_key(&t.path) {
                continue;
            }
            t.id = self.next_id;
            self.next_id += 1;
            t.update_search_text();
            new.push(t.id);
            self.insert_mem(t);
        }
        let items: Vec<Track> = new.iter().filter_map(|id| self.get(*id).cloned()).collect();
        if !items.is_empty() {
            self.write(WriteOp::PutTracks(items));
        }
        Ok(new)
    }

    /// Add (or find) a single file, e.g. dropped from the file manager.
    pub fn add_file(&mut self, path: &Path) -> Result<TrackId> {
        if let Some(t) = self.find_by_path(path) {
            return Ok(t.id);
        }
        let t = scan::read_track(path);
        let ids = self.add_scanned(vec![t])?;
        ids.first()
            .copied()
            .ok_or_else(|| LibraryError::Db("Track konnte nicht angelegt werden".into()))
    }

    /// Modify a track and persist it.
    pub fn update<F: FnOnce(&mut Track)>(&mut self, id: TrackId, f: F) -> Result<()> {
        let Some(&i) = self.index.get(&id) else {
            return Ok(());
        };
        f(&mut self.tracks[i]);
        self.tracks[i].update_search_text();
        self.revision += 1;
        self.write(WriteOp::PutTracks(vec![self.tracks[i].clone()]));
        Ok(())
    }

    /// Store analysis results.
    pub fn set_analysis(
        &mut self,
        id: TrackId,
        bpm: f64,
        grid_offset: f64,
        key: Option<String>,
    ) -> Result<()> {
        let beats = self.mix_beats;
        self.update(id, |t| {
            if bpm > 0.0 {
                t.auto_grid = Some((bpm, grid_offset));
                // Locked, imported or hand-corrected grids stay untouched;
                // key (and loudness, stored separately) are still updated.
                if t.grid_follows_analysis() {
                    t.bpm = bpm;
                    t.grid_offset = grid_offset;
                }
            }
            if let Some(k) = key {
                t.key = k;
            }
            t.analyzed = true;
            t.refresh_mix_points(beats);
        })
    }

    /// Store a hand-corrected beatgrid; it is locked automatically.
    pub fn set_manual_grid(&mut self, id: TrackId, bpm: f64, grid_offset: f64) -> Result<()> {
        let beats = self.mix_beats;
        self.update(id, |t| {
            t.bpm = bpm;
            t.grid_offset = grid_offset;
            t.grid.clear();
            t.grid_source = GridSource::Manual;
            t.grid_locked = true;
            t.refresh_mix_points(beats);
        })
    }

    /// Store a hand-corrected (possibly variable) beatgrid; it is locked.
    pub fn set_manual_beat_grid(
        &mut self,
        id: TrackId,
        g: &analysis::grid::BeatGrid,
    ) -> Result<()> {
        let beats = self.mix_beats;
        self.update(id, |t| {
            t.set_beat_grid(g);
            t.grid_source = GridSource::Manual;
            t.grid_locked = true;
            t.refresh_mix_points(beats);
        })
    }

    /// Store the variable grid of the analysis (empty = constant tempo).
    /// Applied like [`Library::set_analysis`]: not over locked, imported or
    /// hand-corrected grids.
    pub fn set_analysis_grid(
        &mut self,
        id: TrackId,
        markers: Vec<analysis::grid::GridMarker>,
    ) -> Result<()> {
        let beats = self.mix_beats;
        self.update(id, |t| {
            t.auto_markers = markers.clone();
            if t.grid_follows_analysis() {
                let g = analysis::grid::BeatGrid::from_markers(markers);
                if g.is_variable() {
                    t.set_beat_grid(&g);
                } else {
                    t.grid.clear();
                }
                t.refresh_mix_points(beats);
            }
        })
    }

    /// Back to a constant grid with the analysed tempo (ignores a variable
    /// analysis result). Returns the restored grid.
    pub fn reset_grid_constant(&mut self, id: TrackId) -> Result<Option<(f64, f64)>> {
        let beats = self.mix_beats;
        let mut restored = None;
        self.update(id, |t| {
            t.grid_source = GridSource::Auto;
            t.grid_locked = false;
            t.grid.clear();
            if let Some((bpm, off)) = t.auto_grid {
                t.bpm = bpm;
                t.grid_offset = off;
                restored = Some((bpm, off));
            }
            t.refresh_mix_points(beats);
        })?;
        Ok(restored)
    }

    /// Lock or unlock the grid of a track.
    pub fn set_grid_locked(&mut self, id: TrackId, locked: bool) -> Result<()> {
        self.update(id, |t| t.grid_locked = locked)
    }

    /// Back to the automatic analysis result. Returns the restored grid, or
    /// `None` if the track was never analysed by us (then it needs analysis).
    pub fn reset_grid(&mut self, id: TrackId) -> Result<Option<(f64, f64)>> {
        let mut restored = None;
        let beats = self.mix_beats;
        self.update(id, |t| {
            t.grid_source = GridSource::Auto;
            t.grid_locked = false;
            if let Some((bpm, off)) = t.auto_grid {
                t.bpm = bpm;
                t.grid_offset = off;
                restored = Some((bpm, off));
            }
            t.grid.clear();
            let auto = analysis::grid::BeatGrid::from_markers(t.auto_markers.clone());
            if auto.is_variable() {
                t.set_beat_grid(&auto);
            }
            t.refresh_mix_points(beats);
        })?;
        Ok(restored)
    }

    /// Store the audible range from the analysis and refresh the automatic
    /// mix points.
    pub fn set_audible(&mut self, id: TrackId, audible: Option<(f64, f64)>) -> Result<()> {
        let beats = self.mix_beats;
        self.update(id, |t| {
            if audible.is_some() {
                t.audible = audible;
            }
            t.refresh_mix_points(beats);
        })
    }

    /// Set a mix point by hand (`out` = mix-out, else mix-in). `None` returns
    /// to the automatic point.
    pub fn set_mix_point(&mut self, id: TrackId, out: bool, at: Option<f64>) -> Result<()> {
        let beats = self.mix_beats;
        self.update(id, |t| {
            if out {
                t.mix_out_manual = at.is_some();
                t.mix_out = at;
            } else {
                t.mix_in_manual = at.is_some();
                t.mix_in = at;
            }
            t.refresh_mix_points(beats);
        })
    }

    /// Store cue point and hot cues of a track.
    pub fn set_cues(
        &mut self,
        id: TrackId,
        cue_point: f64,
        positions: [Option<f64>; HOT_CUES],
    ) -> Result<()> {
        self.update(id, |t| {
            t.cue_point = cue_point;
            for (i, p) in positions.iter().enumerate() {
                t.hot_cues[i] = p.map(|pos| HotCue {
                    position: pos,
                    color: t.hot_cues[i]
                        .as_ref()
                        .map(|h| h.color)
                        .unwrap_or(HOT_CUE_COLORS[i]),
                    label: t.hot_cues[i]
                        .as_ref()
                        .map(|h| h.label.clone())
                        .unwrap_or_default(),
                });
            }
        })
    }

    /// Remove tracks from the collection (files are not touched).
    pub fn remove(&mut self, ids: &[TrackId]) -> Result<()> {
        for id in ids {
            if let Some(i) = self.index.remove(id) {
                let t = self.tracks.swap_remove(i);
                self.by_path.remove(&t.path);
                if i < self.tracks.len() {
                    let moved = self.tracks[i].id;
                    self.index.insert(moved, i);
                }
            }
        }
        let mut changed = Vec::new();
        for l in &mut self.lists {
            let before = l.tracks.len();
            l.tracks.retain(|t| !ids.contains(t));
            if l.tracks.len() != before {
                changed.push(l.clone());
            }
        }
        self.revision += 1;
        // SQLite removes cues, markers and list entries with the track; the
        // changed lists are written anyway (also for the old file).
        self.write(WriteOp::DeleteTracks(ids.to_vec()));
        for l in changed {
            self.write(WriteOp::PutList(l));
        }
        Ok(())
    }

    /// Remember an imported folder.
    pub fn add_folder(&mut self, p: PathBuf) -> Result<()> {
        if !self.folders.contains(&p) {
            self.folders.push(p);
            self.write(WriteOp::SetFolders(self.folders.clone()));
        }
        Ok(())
    }

    // ----- lists ------------------------------------------------------------

    /// All playlists and crates.
    pub fn lists(&self) -> &[TrackList] {
        &self.lists
    }

    /// Get a list.
    pub fn list(&self, id: u64) -> Option<&TrackList> {
        self.lists.iter().find(|l| l.id == id)
    }

    /// Create a playlist or crate.
    pub fn create_list(&mut self, name: &str, kind: ListKind) -> Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        let l = TrackList {
            id,
            name: name.to_string(),
            kind,
            tracks: Vec::new(),
            ..Default::default()
        };
        self.write(WriteOp::PutList(l.clone()));
        self.lists.push(l);
        Ok(id)
    }

    fn save_list(&self, id: u64) -> Result<()> {
        if let Some(l) = self.list(id) {
            self.write(WriteOp::PutList(l.clone()));
        }
        Ok(())
    }

    /// Rename a list.
    pub fn rename_list(&mut self, id: u64, name: &str) -> Result<()> {
        if let Some(l) = self.lists.iter_mut().find(|l| l.id == id) {
            l.name = name.to_string();
        }
        self.save_list(id)
    }

    /// Delete a list.
    pub fn delete_list(&mut self, id: u64) -> Result<()> {
        self.lists.retain(|l| l.id != id);
        self.write(WriteOp::DeleteList(id));
        Ok(())
    }

    /// Add tracks to a list (crates ignore duplicates).
    pub fn add_to_list(&mut self, id: u64, tracks: &[TrackId]) -> Result<()> {
        if let Some(l) = self.lists.iter_mut().find(|l| l.id == id) {
            for t in tracks {
                if l.kind == ListKind::Crate && l.tracks.contains(t) {
                    continue;
                }
                l.tracks.push(*t);
            }
        }
        self.save_list(id)
    }

    /// Remove the entries at `positions` from a list.
    pub fn remove_from_list(&mut self, id: u64, tracks: &[TrackId]) -> Result<()> {
        if let Some(l) = self.lists.iter_mut().find(|l| l.id == id) {
            l.tracks.retain(|t| !tracks.contains(t));
        }
        self.save_list(id)
    }

    /// Move a playlist entry from one position to another.
    pub fn move_in_list(&mut self, id: u64, from: usize, to: usize) -> Result<()> {
        if let Some(l) = self.lists.iter_mut().find(|l| l.id == id) {
            if from < l.tracks.len() && to < l.tracks.len() {
                let t = l.tracks.remove(from);
                l.tracks.insert(to, t);
            }
        }
        self.save_list(id)
    }

    // ----- history ----------------------------------------------------------

    /// Record that a track was played.
    pub fn record_play(&mut self, id: TrackId) -> Result<()> {
        let now = now_millis();
        let entry = HistoryEntry {
            played_at_ms: now,
            track: id,
        };
        self.history.push(entry);
        self.write(WriteOp::AddHistory(entry));
        let secs = now / 1000;
        self.update(id, |t| {
            t.play_count += 1;
            t.last_played = Some(secs);
        })
    }

    /// The play history, oldest first.
    pub fn history(&self) -> &[HistoryEntry] {
        &self.history
    }

    // ----- search -----------------------------------------------------------

    /// Ids of the tracks in a source, in source order.
    pub fn source_ids(&self, source: Source) -> Vec<TrackId> {
        match source {
            Source::Collection => self.tracks.iter().map(|t| t.id).collect(),
            Source::List(id) => self.list(id).map(|l| l.tracks.clone()).unwrap_or_default(),
            Source::History => self.history.iter().rev().map(|h| h.track).collect(),
            Source::Smart(id) => self.smart_ids(
                id,
                &search::MatchCtx {
                    now_secs: now_secs(),
                    ..Default::default()
                },
            ),
            Source::Folder(key, recursive) => self
                .folder_path(key)
                .map(|p| self.folder_ids(&p, recursive))
                .unwrap_or_default(),
            Source::Session(start) => self
                .sessions()
                .into_iter()
                .find(|s| s.start_ms == start)
                .map(|s| s.entries.iter().map(|h| h.track).collect())
                .unwrap_or_default(),
        }
    }

    /// Filter and sort. Every whitespace separated word of `query` must
    /// appear in title, artist, album, genre, key, BPM, comment or file name;
    /// field filters (`bpm:120-128`, …) see [`search`].
    pub fn query(
        &self,
        source: Source,
        query: &str,
        sort: SortColumn,
        ascending: bool,
    ) -> Vec<TrackId> {
        let ctx = search::MatchCtx {
            now_secs: now_secs(),
            ..Default::default()
        };
        self.query_parsed(source, &search::parse(query), &ctx, sort, ascending)
    }

    /// [`Library::query`] with a parsed search and its context.
    pub fn query_parsed(
        &self,
        source: Source,
        q: &search::Query,
        ctx: &search::MatchCtx,
        sort: SortColumn,
        ascending: bool,
    ) -> Vec<TrackId> {
        let mut ids: Vec<(usize, TrackId)> = self
            .source_ids(source)
            .into_iter()
            .enumerate()
            .filter(|(_, id)| self.get(*id).is_some_and(|t| q.matches(t, ctx)))
            .collect();
        if sort != SortColumn::Index {
            // Keys are computed once per track (lower-casing strings inside the
            // comparator allocated millions of times for big libraries and
            // blocked the GUI thread for tens of milliseconds).
            ids.sort_by_cached_key(|(i, id)| (self.get(*id).map(|t| sort_key(t, sort)), *i));
        }
        if !ascending {
            ids.reverse();
        }
        ids.into_iter().map(|(_, id)| id).collect()
    }

    /// Sort ids by a column.
    pub fn sorted(&self, ids: Vec<TrackId>, sort: SortColumn, ascending: bool) -> Vec<TrackId> {
        let mut v: Vec<(usize, TrackId)> = ids.into_iter().enumerate().collect();
        v.sort_by_cached_key(|(i, id)| (self.get(*id).map(|t| sort_key(t, sort)), *i));
        if !ascending {
            v.reverse();
        }
        v.into_iter().map(|(_, id)| id).collect()
    }
}

fn camelot_rank(k: &str) -> u32 {
    if k.is_empty() {
        return u32::MAX;
    }
    let (num, letter) = k.split_at(k.len() - 1);
    num.parse::<u32>().unwrap_or(99) * 2 + if letter == "B" { 1 } else { 0 }
}

impl Library {
    /// Merge a foreign library (Rekordbox/Traktor). Tracks are matched by
    /// path; unknown tracks are added. Returns (new, updated, playlists).
    pub fn merge_external(
        &mut self,
        ext: external::ExternalLibrary,
    ) -> Result<(usize, usize, usize)> {
        let mut new_tracks = Vec::new();
        let mut updated = 0;
        let mut ext_to_id: HashMap<String, TrackId> = HashMap::new();
        for e in &ext.tracks {
            if let Some(id) = self.find_by_path(&e.path).map(|t| t.id) {
                ext_to_id.insert(e.ext_id.clone(), id);
                let e = e.clone();
                self.update(id, |t| apply_external(t, &e))?;
                updated += 1;
            } else {
                let mut t = Track {
                    path: e.path.clone(),
                    title: if e.title.is_empty() {
                        e.path
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_default()
                    } else {
                        e.title.clone()
                    },
                    added: now_secs(),
                    ..Default::default()
                };
                apply_external(&mut t, e);
                new_tracks.push((e.ext_id.clone(), t));
            }
        }
        let (keys, tracks): (Vec<String>, Vec<Track>) = new_tracks.into_iter().unzip();
        let added = tracks.len();
        let paths: Vec<PathBuf> = tracks.iter().map(|t| t.path.clone()).collect();
        self.add_scanned(tracks)?;
        for (k, p) in keys.into_iter().zip(paths) {
            if let Some(t) = self.find_by_path(&p) {
                ext_to_id.insert(k, t.id);
            }
        }
        let mut lists = 0;
        for (k, (name, entries)) in ext.playlists.into_iter().enumerate() {
            let ids: Vec<TrackId> = entries
                .iter()
                .filter_map(|e| ext_to_id.get(e).copied())
                .collect();
            if ids.is_empty() {
                continue;
            }
            let id = self.create_list(&name, ListKind::Playlist)?;
            self.add_to_list(id, &ids)?;
            // The folder structure of the other program.
            let mut parent = None;
            for f in ext.playlist_folders.get(k).into_iter().flatten() {
                parent = Some(
                    match self
                        .list_folders()
                        .iter()
                        .find(|x| x.parent == parent && x.name == *f)
                    {
                        Some(x) => x.id,
                        None => self.create_list_folder(f, parent)?,
                    },
                );
            }
            if parent.is_some() {
                self.move_to_folder(id, parent)?;
            }
            lists += 1;
        }
        Ok((added, updated, lists))
    }
}

fn apply_external(t: &mut Track, e: &external::ExternalTrack) {
    let fill = |dst: &mut String, src: &str| {
        if dst.is_empty() && !src.is_empty() {
            *dst = src.to_string();
        }
    };
    fill(&mut t.artist, &e.artist);
    fill(&mut t.album, &e.album);
    fill(&mut t.genre, &e.genre);
    if !e.key.is_empty() {
        t.key = e.key.clone();
    }
    // A grid locked here (e.g. corrected by hand) wins over the import.
    if !t.grid_locked {
        if e.bpm > 0.0 {
            t.bpm = e.bpm;
            t.grid_source = GridSource::Imported;
        }
        if let Some(g) = e.grid_offset {
            t.grid_offset = g;
            t.grid_source = GridSource::Imported;
        }
        // Several tempo markers (rekordbox TEMPO, Traktor grid markers).
        t.grid.clear();
        if e.tempo_points.len() > 1 {
            let pts: Vec<(f64, f64, Option<u8>)> = e
                .tempo_points
                .iter()
                .map(|&(time, bpm, bar)| (time, if bpm > 0.0 { bpm } else { e.bpm }, bar))
                .collect();
            let g = analysis::grid::BeatGrid::from_tempo_points(&pts);
            if g.is_variable() {
                t.set_beat_grid(&g);
                t.grid_source = GridSource::Imported;
            }
        }
    }
    if e.duration > 0.0 {
        t.duration = e.duration;
    }
    if let Some(c) = e.cue_point {
        t.cue_point = c;
    }
    for &(slot, pos, color) in &e.hot_cues {
        if slot < HOT_CUES {
            t.hot_cues[slot] = Some(HotCue {
                position: pos,
                color: color.unwrap_or(HOT_CUE_COLORS[slot]),
                label: String::new(),
            });
        }
    }
    t.update_search_text();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str, bpm: f64, key: &str) -> Track {
        let mut t = Track {
            path: PathBuf::from(format!("/music/{artist} - {title}.mp3")),
            title: title.into(),
            artist: artist.into(),
            bpm,
            key: key.into(),
            ..Default::default()
        };
        t.update_search_text();
        t
    }

    fn sample() -> Library {
        let mut lib = Library::in_memory();
        lib.add_scanned(vec![
            track("Sunrise", "Alpha", 124.0, "8A"),
            track("Moonlight", "Beta", 128.0, "5B"),
            track("Deep Sunrise", "Gamma", 120.0, "12A"),
        ])
        .unwrap();
        lib
    }

    #[test]
    fn search_matches_all_terms() {
        let lib = sample();
        assert_eq!(
            lib.query(Source::Collection, "sunrise", SortColumn::Title, true)
                .len(),
            2
        );
        assert_eq!(
            lib.query(Source::Collection, "sunrise gamma", SortColumn::Title, true)
                .len(),
            1
        );
        assert_eq!(
            lib.query(Source::Collection, "128", SortColumn::Title, true)
                .len(),
            1
        );
        assert_eq!(
            lib.query(Source::Collection, "", SortColumn::Title, true)
                .len(),
            3
        );
        assert!(lib
            .query(Source::Collection, "zzz", SortColumn::Title, true)
            .is_empty());
    }

    #[test]
    fn sorting() {
        let lib = sample();
        let by_bpm = lib.query(Source::Collection, "", SortColumn::Bpm, true);
        let bpms: Vec<f64> = by_bpm.iter().map(|id| lib.get(*id).unwrap().bpm).collect();
        assert_eq!(bpms, vec![120.0, 124.0, 128.0]);
        let by_key = lib.query(Source::Collection, "", SortColumn::Key, false);
        let keys: Vec<&str> = by_key
            .iter()
            .map(|id| lib.get(*id).unwrap().key.as_str())
            .collect();
        assert_eq!(keys, vec!["12A", "8A", "5B"]);
    }

    #[test]
    fn duplicates_are_skipped() {
        let mut lib = sample();
        let ids = lib
            .add_scanned(vec![track("Sunrise", "Alpha", 124.0, "8A")])
            .unwrap();
        assert!(ids.is_empty());
        assert_eq!(lib.len(), 3);
    }

    #[test]
    fn playlists_crates_and_history() {
        let mut lib = sample();
        let ids = lib.source_ids(Source::Collection);
        let p = lib.create_list("Set", ListKind::Playlist).unwrap();
        lib.add_to_list(p, &[ids[0], ids[1], ids[0]]).unwrap();
        assert_eq!(lib.list(p).unwrap().tracks.len(), 3);
        let c = lib.create_list("Crate", ListKind::Crate).unwrap();
        lib.add_to_list(c, &[ids[0], ids[0]]).unwrap();
        assert_eq!(lib.list(c).unwrap().tracks.len(), 1);
        lib.move_in_list(p, 0, 2).unwrap();
        assert_eq!(lib.list(p).unwrap().tracks, vec![ids[1], ids[0], ids[0]]);
        lib.record_play(ids[2]).unwrap();
        assert_eq!(lib.source_ids(Source::History), vec![ids[2]]);
        assert_eq!(lib.get(ids[2]).unwrap().play_count, 1);
        lib.remove(&[ids[0]]).unwrap();
        assert_eq!(lib.list(p).unwrap().tracks, vec![ids[1]]);
        assert!(lib.get(ids[0]).is_none());
        assert!(lib.get(ids[1]).is_some());
    }

    #[test]
    fn persists_to_disk() {
        let dir = std::env::temp_dir().join(format!("cratedeck_lib_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("lib.redb");
        let id;
        {
            let mut lib = Library::open(&path).unwrap();
            lib.add_scanned(vec![track("Persist", "Me", 125.0, "1A")])
                .unwrap();
            id = lib.tracks()[0].id;
            lib.set_cues(
                id,
                1.5,
                [Some(10.0), None, None, None, None, None, None, Some(99.0)],
            )
            .unwrap();
            let l = lib.create_list("Saved", ListKind::Crate).unwrap();
            lib.add_to_list(l, &[id]).unwrap();
            lib.record_play(id).unwrap();
            lib.add_folder(PathBuf::from("/music")).unwrap();
        }
        let lib = Library::open(&path).unwrap();
        let t = lib.get(id).unwrap();
        assert_eq!(t.title, "Persist");
        assert_eq!(t.cue_point, 1.5);
        assert_eq!(t.hot_cues[0].as_ref().unwrap().position, 10.0);
        assert_eq!(t.hot_cues[7].as_ref().unwrap().color, HOT_CUE_COLORS[7]);
        assert_eq!(lib.lists().len(), 1);
        assert_eq!(lib.history().len(), 1);
        assert_eq!(lib.folders, vec![PathBuf::from("/music")]);
        assert!(lib.search_ok());
    }

    #[test]
    fn locked_grid_survives_reanalysis() {
        let mut lib = sample();
        let id = lib.tracks()[0].id;
        // First analysis sets the grid.
        lib.set_analysis(id, 124.0, 0.1, Some("8A".into())).unwrap();
        assert_eq!(lib.get(id).unwrap().bpm, 124.0);
        // Manual correction → locked.
        lib.set_manual_grid(id, 123.5, 0.25).unwrap();
        let t = lib.get(id).unwrap();
        assert!(t.grid_locked && t.grid_source == GridSource::Manual);
        // Re-analysis changes key, not the grid.
        lib.set_analysis(id, 61.7, 0.9, Some("9A".into())).unwrap();
        let t = lib.get(id).unwrap();
        assert_eq!((t.bpm, t.grid_offset), (123.5, 0.25));
        assert_eq!(t.key, "9A");
        assert_eq!(t.auto_grid, Some((61.7, 0.9)));
        // Unlocking alone keeps the manual grid (source stays Manual) …
        lib.set_grid_locked(id, false).unwrap();
        lib.set_analysis(id, 61.7, 0.9, None).unwrap();
        assert_eq!(lib.get(id).unwrap().bpm, 123.5);
        // … reset goes back to the analysis result.
        assert_eq!(lib.reset_grid(id).unwrap(), Some((61.7, 0.9)));
        let t = lib.get(id).unwrap();
        assert_eq!(
            (t.bpm, t.grid_source, t.grid_locked),
            (61.7, GridSource::Auto, false)
        );
    }

    #[test]
    fn imported_grid_is_kept() {
        let mut lib = sample();
        let id = lib.tracks()[0].id;
        lib.update(id, |t| {
            apply_external(
                t,
                &external::ExternalTrack {
                    bpm: 126.0,
                    grid_offset: Some(0.05),
                    ..Default::default()
                },
            )
        })
        .unwrap();
        assert_eq!(lib.get(id).unwrap().grid_source, GridSource::Imported);
        lib.set_analysis(id, 63.0, 0.4, None).unwrap();
        let t = lib.get(id).unwrap();
        assert_eq!((t.bpm, t.grid_offset), (126.0, 0.05));
    }

    #[test]
    fn variable_grids_from_import_analysis_and_reset() {
        use analysis::grid::{BeatGrid, GridMarker};
        let mut lib = sample();
        let id = lib.tracks()[0].id;
        // Import with two tempo markers → variable grid, bpm = mean tempo.
        lib.update(id, |t| {
            apply_external(
                t,
                &external::ExternalTrack {
                    bpm: 100.0,
                    grid_offset: Some(0.5),
                    tempo_points: vec![(0.5, 100.0, None), (48.5, 104.0, None)],
                    ..Default::default()
                },
            )
        })
        .unwrap();
        let t = lib.get(id).unwrap().clone();
        assert!(t.tempo_variable());
        assert_eq!(t.grid_source, GridSource::Imported);
        assert!((t.beat_grid().bpm_at(60.0) - 104.0).abs() < 1e-9);
        assert!((t.grid_offset - 0.5).abs() < 1e-9, "first downbeat");
        // The analysis does not overwrite an imported grid…
        let var = vec![
            GridMarker {
                time: 0.3,
                beat: 0,
                bpm: 120.0,
            },
            GridMarker {
                time: 32.3,
                beat: 64,
                bpm: 118.0,
            },
        ];
        lib.set_analysis(id, 119.0, 0.3, None).unwrap();
        lib.set_analysis_grid(id, var.clone()).unwrap();
        assert!((lib.get(id).unwrap().beat_grid().bpm_at(60.0) - 104.0).abs() < 1e-9);
        // …but "reset" goes back to it, "constant" to one tempo.
        lib.reset_grid(id).unwrap();
        let t = lib.get(id).unwrap();
        assert_eq!(t.beat_grid(), BeatGrid::from_markers(var.clone()));
        assert_eq!(t.grid_source, GridSource::Auto);
        lib.reset_grid_constant(id).unwrap();
        let t = lib.get(id).unwrap();
        assert!(!t.tempo_variable());
        assert_eq!((t.bpm, t.grid_offset), (119.0, 0.3));
        // A hand-made variable grid is locked.
        let g = BeatGrid::constant(120.0, 0.3)
            .with_marker_at(20.0)
            .with_bpm_at(122.0, 30.0);
        lib.set_manual_beat_grid(id, &g).unwrap();
        let t = lib.get(id).unwrap();
        assert!(t.grid_locked && t.tempo_variable());
        assert_eq!(t.beat_grid(), g);
        // Analysis follows again for an unlocked automatic grid.
        lib.reset_grid_constant(id).unwrap();
        lib.set_analysis_grid(id, var.clone()).unwrap();
        assert!(lib.get(id).unwrap().tempo_variable());
        lib.set_analysis_grid(id, Vec::new()).unwrap();
        assert!(!lib.get(id).unwrap().tempo_variable());
    }

    #[test]
    fn manual_mix_points_win_and_grid_changes_move_automatic_ones() {
        let mut lib = Library::in_memory();
        let id = lib.add_file(Path::new("/music/mix.mp3")).unwrap_or(1);
        let ids = lib
            .add_scanned(vec![Track {
                path: PathBuf::from("/music/mix2.mp3"),
                title: "Mix".into(),
                duration: 200.0,
                ..Default::default()
            }])
            .unwrap();
        let id = ids.first().copied().unwrap_or(id);
        lib.set_analysis(id, 120.0, 0.0, Some("8A".into())).unwrap();
        lib.set_audible(id, Some((4.1, 190.0))).unwrap();
        let t = lib.get(id).unwrap();
        assert_eq!(t.mix_in, Some(6.0), "first bar start after 4.1 s");
        assert_eq!(t.mix_out, Some(174.0), "32 beats (16 s) end by 190 s");
        // A corrected grid (locked) moves the automatic points along.
        lib.set_manual_grid(id, 120.0, 0.5).unwrap();
        assert_eq!(lib.get(id).unwrap().mix_in, Some(4.5));
        // Manual points win and survive a new analysis.
        lib.set_mix_point(id, false, Some(10.0)).unwrap();
        lib.set_mix_point(id, true, Some(150.0)).unwrap();
        lib.set_analysis(id, 121.0, 0.1, None).unwrap();
        lib.set_audible(id, Some((0.0, 199.0))).unwrap();
        let t = lib.get(id).unwrap();
        assert_eq!(t.mix_points(32), (10.0, 150.0));
        // Back to automatic.
        lib.set_mix_point(id, false, None).unwrap();
        let t = lib.get(id).unwrap();
        assert!(!t.mix_in_manual);
        assert_eq!(t.mix_in, Some(0.5));
    }

    #[test]
    fn old_database_without_grid_fields_loads() {
        let dir = std::env::temp_dir().join(format!("cratedeck_lib_old_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.redb");
        {
            // A track record as written by versions before the grid fields.
            let old = br#"{"id":7,"path":"/music/old.mp3","title":"Old","artist":"A","album":"","genre":"","comment":"","bpm":128.0,"key":"8A","duration":300.0,"grid_offset":0.2,"cue_point":0.0,"hot_cues":[null,null,null,null,null,null,null,null],"analyzed":true,"added":1,"play_count":0,"last_played":null,"file_size":10,"rating":0}"#;
            let db = Database::create(&path).unwrap();
            let w = db.begin_write().unwrap();
            {
                let mut tbl = w.open_table(TRACKS).unwrap();
                tbl.insert(7u64, old.as_slice()).unwrap();
            }
            w.commit().unwrap();
        }
        let lib = Library::open(&path).unwrap();
        let t = lib.get(7).expect("old track loaded");
        assert_eq!(t.bpm, 128.0);
        assert_eq!(t.grid_source, GridSource::Auto);
        assert!(!t.grid_locked);
        assert!(t.auto_grid.is_none());
        // Automix fields (newer than this record) default and still work.
        assert!(t.audible.is_none() && t.mix_in.is_none() && !t.mix_in_manual);
        let (i, o) = t.mix_points(32);
        assert!(i >= 0.0 && o > i && o < 300.0, "{i} {o}");
        drop(lib);
        let _ = std::fs::remove_dir_all(&dir);
    }

    impl Library {
        fn search_ok(&self) -> bool {
            !self
                .query(Source::Collection, "persist", SortColumn::Title, true)
                .is_empty()
        }
    }

    #[test]
    fn large_collection_search_is_fast() {
        let mut lib = Library::in_memory();
        let tracks: Vec<Track> = (0..50_000)
            .map(|i| {
                track(
                    &format!("Track {i}"),
                    &format!("Artist {}", i % 997),
                    100.0 + (i % 60) as f64,
                    "8A",
                )
            })
            .collect();
        lib.add_scanned(tracks).unwrap();
        let start = std::time::Instant::now();
        let r = lib.query(Source::Collection, "artist 99", SortColumn::Bpm, true);
        let el = start.elapsed();
        assert!(!r.is_empty());
        // No wall-clock limit in a normal test (CI machines vary); the time
        // is printed for QA.
        eprintln!("query took {el:?}");
    }

    #[test]
    fn merges_external_library() {
        let mut lib = sample();
        let existing = lib.tracks()[0].path.clone();
        let ext = external::ExternalLibrary {
            tracks: vec![
                external::ExternalTrack {
                    ext_id: "1".into(),
                    path: existing,
                    bpm: 125.5,
                    hot_cues: vec![(2, 33.0, None)],
                    ..Default::default()
                },
                external::ExternalTrack {
                    ext_id: "2".into(),
                    path: PathBuf::from("/other/new.mp3"),
                    title: "New".into(),
                    ..Default::default()
                },
            ],
            playlists: vec![("Imported".into(), vec!["2".into(), "1".into()])],
            playlist_folders: vec![vec!["Promos".into(), "2024".into()]],
        };
        let (added, updated, lists) = lib.merge_external(ext).unwrap();
        assert_eq!((added, updated, lists), (1, 1, 1));
        assert_eq!(lib.len(), 4);
        assert_eq!(lib.tracks()[0].bpm, 125.5);
        assert_eq!(lib.lists()[0].tracks.len(), 2);
        // The folder structure of the other program comes along.
        let f = lib.lists()[0].folder.expect("in a folder");
        let inner = lib.list_folders().iter().find(|x| x.id == f).unwrap();
        assert_eq!(inner.name, "2024");
        let outer = lib
            .list_folders()
            .iter()
            .find(|x| Some(x.id) == inner.parent)
            .unwrap();
        assert_eq!((outer.name.as_str(), outer.parent), ("Promos", None));
    }
}

/// Precomputed sort key of one track.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum SortKey {
    /// Text: (is_empty, lower-case primary, lower-case secondary) – empty last.
    Text(bool, String, String),
    /// Number with a total order (f64 bits mapped to sortable u64).
    Num(u64),
}

fn f64_key(v: f64) -> u64 {
    let b = v.to_bits();
    if b >> 63 == 1 {
        !b
    } else {
        b | (1 << 63)
    }
}

fn sort_key(t: &Track, sort: SortColumn) -> SortKey {
    let text = |a: &str, b: &str| SortKey::Text(a.is_empty(), a.to_lowercase(), b.to_lowercase());
    match sort {
        SortColumn::Index => SortKey::Num(0),
        SortColumn::Title => text(&t.title, ""),
        SortColumn::Artist => text(&t.artist, &t.title),
        SortColumn::Album => text(&t.album, ""),
        SortColumn::Genre => text(&t.genre, ""),
        SortColumn::Bpm => SortKey::Num(f64_key(t.bpm)),
        SortColumn::Key => SortKey::Num(camelot_rank(&t.key) as u64),
        SortColumn::Duration => SortKey::Num(f64_key(t.duration)),
        SortColumn::Added => SortKey::Num(t.added),
        SortColumn::Plays => SortKey::Num(t.play_count as u64),
        SortColumn::Year => SortKey::Num(t.year as u64),
        SortColumn::Rating => SortKey::Num(t.rating as u64),
        SortColumn::LastPlayed => SortKey::Num(t.last_played.unwrap_or(0)),
        SortColumn::Loudness => SortKey::Num(f64_key(t.loudness.unwrap_or(-99.0))),
        SortColumn::Bitrate => SortKey::Num(t.bitrate as u64),
        SortColumn::Comment => text(&t.comment, ""),
        SortColumn::Color => SortKey::Num(t.color.map(|c| c as u64 + 1).unwrap_or(0)),
    }
}

impl Library {
    /// Run `f`; everything it writes goes to the database in one
    /// transaction (all or nothing).
    pub(crate) fn in_one_transaction<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let nested = match self.batch.lock() {
            Ok(mut b) if b.is_none() => {
                *b = Some(Vec::new());
                false
            }
            _ => true,
        };
        if nested {
            return f(self);
        }
        let out = f(self);
        let ops = self.batch.lock().ok().and_then(|mut b| b.take());
        if let Some(ops) = ops.filter(|o| !o.is_empty()) {
            self.write(WriteOp::Batch(ops));
        }
        out
    }
}
