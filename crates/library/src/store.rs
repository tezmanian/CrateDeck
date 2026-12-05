//! The internal storage interface of the library.
//!
//! [`crate::Library`] keeps everything in memory and hands every change to
//! a [`Store`] as a [`WriteOp`]. Two stores exist: SQLite (the normal one,
//! [`crate::sqlite`]) and the old redb file ([`crate::legacy`]), which is only
//! used to take an old library over – or, if that fails, to keep working
//! with it until the next start.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::{HistoryEntry, Result, Track, TrackId, TrackList};

/// One change to persist.
#[derive(Debug, Clone, PartialEq)]
pub enum WriteOp {
    /// Insert or replace tracks (with their cues and grid markers).
    PutTracks(Vec<Track>),
    /// Delete tracks (their cues, markers and list entries go with them).
    DeleteTracks(Vec<TrackId>),
    /// Insert or replace a list with its entries in order.
    PutList(TrackList),
    /// Delete a list.
    DeleteList(u64),
    /// Append to the play history.
    AddHistory(HistoryEntry),
    /// Store a setting (JSON text).
    SetSetting(String, String),
    /// Replace the list of imported folders.
    SetFolders(Vec<PathBuf>),
}

/// Everything a store holds, read at start.
#[derive(Debug, Default, Clone)]
pub struct Loaded {
    /// Tracks, ordered by id.
    pub tracks: Vec<Track>,
    /// Playlists and crates.
    pub lists: Vec<TrackList>,
    /// Play history, oldest first.
    pub history: Vec<HistoryEntry>,
    /// Imported folders.
    pub folders: Vec<PathBuf>,
    /// Settings (key → JSON text).
    pub settings: HashMap<String, String>,
}

/// A place the library is persisted in.
pub trait Store: Send {
    /// Read everything.
    fn load(&mut self) -> Result<Loaded>;
    /// Apply changes in one transaction (all or nothing).
    fn apply(&mut self, ops: &[WriteOp]) -> Result<()>;
    /// Write a consistent copy of the database to `to`.
    fn backup_to(&mut self, to: &Path) -> Result<()>;
}
