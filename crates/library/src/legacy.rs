//! The old redb library (`library.redb`, CrateDeck up to 0.5).
//!
//! Only kept to take an old library over into SQLite ([`migrate`]). If that
//! fails, [`RedbStore`] lets CrateDeck keep working with the old file until
//! the next start (the takeover is tried again then). This module can be
//! removed once no supported version writes redb any more (planned: two
//! releases after the switch, see the CHANGELOG).

use std::path::Path;

use redb::{Database, ReadableTable, TableDefinition};

use crate::sqlite::{self, sql_err, Counts, SqliteStore};
use crate::store::{Loaded, Store, WriteOp};
use crate::{HistoryEntry, LibraryError, Result, Track, TrackList};

pub(crate) const TRACKS: TableDefinition<u64, &[u8]> = TableDefinition::new("tracks");
pub(crate) const LISTS: TableDefinition<u64, &[u8]> = TableDefinition::new("lists");
pub(crate) const HISTORY: TableDefinition<u64, u64> = TableDefinition::new("history");
pub(crate) const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");

pub(crate) fn db_err<E: std::fmt::Display>(e: E) -> LibraryError {
    LibraryError::Db(e.to_string())
}

/// An entry of the old file that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    /// Table ("tracks", "lists", "meta").
    pub source: String,
    /// Key in that table.
    pub key: String,
    /// The stored bytes.
    pub bytes: Vec<u8>,
    /// Why it could not be read.
    pub reason: String,
}

/// Everything read from an old file, plus what could not be read.
#[derive(Debug, Default)]
pub struct RedbContents {
    /// Readable data.
    pub data: Loaded,
    /// Entries that could not be read.
    pub unreadable: Vec<Unreadable>,
}

/// Read a whole redb library (tables that do not exist count as empty).
pub fn read_redb(path: &Path) -> Result<RedbContents> {
    let db = Database::open(path).map_err(db_err)?;
    let r = db.begin_read().map_err(db_err)?;
    let mut out = RedbContents::default();
    let missing = |e: &redb::TableError| matches!(e, redb::TableError::TableDoesNotExist(_));
    match r.open_table(TRACKS) {
        Ok(t) => {
            for item in t.iter().map_err(db_err)? {
                let (k, v) = item.map_err(db_err)?;
                match serde_json::from_slice::<Track>(v.value()) {
                    Ok(track) => out.data.tracks.push(track),
                    Err(e) => out.unreadable.push(Unreadable {
                        source: "tracks".into(),
                        key: k.value().to_string(),
                        bytes: v.value().to_vec(),
                        reason: e.to_string(),
                    }),
                }
            }
        }
        Err(e) if missing(&e) => {}
        Err(e) => return Err(db_err(e)),
    }
    match r.open_table(LISTS) {
        Ok(t) => {
            for item in t.iter().map_err(db_err)? {
                let (k, v) = item.map_err(db_err)?;
                match serde_json::from_slice::<TrackList>(v.value()) {
                    Ok(l) => out.data.lists.push(l),
                    Err(e) => out.unreadable.push(Unreadable {
                        source: "lists".into(),
                        key: k.value().to_string(),
                        bytes: v.value().to_vec(),
                        reason: e.to_string(),
                    }),
                }
            }
        }
        Err(e) if missing(&e) => {}
        Err(e) => return Err(db_err(e)),
    }
    match r.open_table(HISTORY) {
        Ok(t) => {
            for item in t.iter().map_err(db_err)? {
                let (k, v) = item.map_err(db_err)?;
                out.data.history.push(HistoryEntry {
                    played_at_ms: k.value() / 1000,
                    track: v.value(),
                });
            }
        }
        Err(e) if missing(&e) => {}
        Err(e) => return Err(db_err(e)),
    }
    match r.open_table(META) {
        Ok(t) => {
            for item in t.iter().map_err(db_err)? {
                let (k, v) = item.map_err(db_err)?;
                let key = k.value().to_string();
                let bytes = v.value();
                let parsed = std::str::from_utf8(bytes)
                    .map_err(|e| e.to_string())
                    .and_then(|s| {
                        serde_json::from_str::<serde_json::Value>(s)
                            .map(|_| s.to_string())
                            .map_err(|e| e.to_string())
                    });
                match (key.as_str(), parsed) {
                    ("folders", Ok(s)) => match serde_json::from_str(&s) {
                        Ok(f) => out.data.folders = f,
                        Err(e) => out.unreadable.push(Unreadable {
                            source: "meta".into(),
                            key,
                            bytes: bytes.to_vec(),
                            reason: e.to_string(),
                        }),
                    },
                    (_, Ok(s)) => {
                        out.data.settings.insert(key, s);
                    }
                    (_, Err(reason)) => out.unreadable.push(Unreadable {
                        source: "meta".into(),
                        key,
                        bytes: bytes.to_vec(),
                        reason,
                    }),
                }
            }
        }
        Err(e) if missing(&e) => {}
        Err(e) => return Err(db_err(e)),
    }
    out.data.lists.sort_by_key(|l| l.id);
    Ok(out)
}

/// Result of taking an old library over.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MigrationReport {
    /// What was written (and checked).
    pub counts: Counts,
    /// Entries of the old file that could not be read; kept in the table
    /// `unreadable` of the new database.
    pub unreadable: usize,
    /// List entries pointing to tracks that no longer exist (kept in
    /// `unreadable` too).
    pub dangling_list_items: usize,
    /// How long it took.
    pub millis: u128,
}

/// What the old data should give in the new database.
fn expected_counts(d: &Loaded, known: &std::collections::HashSet<u64>) -> Counts {
    Counts {
        tracks: d.tracks.len() as u64,
        lists: d.lists.len() as u64,
        list_items: d
            .lists
            .iter()
            .flat_map(|l| &l.tracks)
            .filter(|t| known.contains(t))
            .count() as u64,
        hot_cues: d
            .tracks
            .iter()
            .flat_map(|t| &t.hot_cues)
            .filter(|h| h.is_some())
            .count() as u64,
        markers: d
            .tracks
            .iter()
            .map(|t| (t.grid.len() + t.auto_markers.len()) as u64)
            .sum(),
        history: d.history.len() as u64,
    }
}

/// Take the redb library at `redb` over into a new SQLite file `sqlite`.
///
/// Everything is written into a temporary file in one transaction; the
/// counts are compared before it is committed and renamed into place. On
/// any error the temporary file is removed and `redb` is untouched.
/// `progress` gets 0..1.
pub fn migrate(redb: &Path, sqlite: &Path, progress: &dyn Fn(f32)) -> Result<MigrationReport> {
    migrate_inner(redb, sqlite, progress, None)
}

/// Like [`migrate`], but fails on purpose after `n` tracks (tests: an
/// interrupted takeover must leave nothing half-written behind).
#[doc(hidden)]
pub fn migrate_failing_after(redb: &Path, sqlite: &Path, n: usize) -> Result<MigrationReport> {
    migrate_inner(redb, sqlite, &|_| {}, Some(n))
}

fn migrate_inner(
    redb: &Path,
    sqlite: &Path,
    progress: &dyn Fn(f32),
    fail_after: Option<usize>,
) -> Result<MigrationReport> {
    let start = std::time::Instant::now();
    let tmp = sqlite.with_extension("sqlite.part");
    let cleanup = |p: &Path| {
        for ext in ["", "-journal", "-wal", "-shm"] {
            let f = std::path::PathBuf::from(format!("{}{ext}", p.display()));
            let _ = std::fs::remove_file(f);
        }
    };
    cleanup(&tmp);
    let result = (|| -> Result<MigrationReport> {
        progress(0.0);
        let mut contents = read_redb(redb)?;
        // Two records with the same file (should not happen): the first one
        // is taken, the others are kept as unreadable.
        let mut seen = std::collections::HashSet::new();
        let mut kept = Vec::with_capacity(contents.data.tracks.len());
        for t in std::mem::take(&mut contents.data.tracks) {
            if seen.insert(t.path.clone()) {
                kept.push(t);
            } else {
                contents.unreadable.push(Unreadable {
                    source: "tracks".into(),
                    key: t.id.to_string(),
                    bytes: serde_json::to_vec(&t)?,
                    reason: "Datei doppelt in der Bibliothek".into(),
                });
            }
        }
        contents.data.tracks = kept;
        let d = &contents.data;
        let known: std::collections::HashSet<u64> = d.tracks.iter().map(|t| t.id).collect();
        let expected = expected_counts(d, &known);
        let mut store = SqliteStore::open_with(&tmp, false)?;
        let conn = store.conn();
        let tx = conn.transaction().map_err(sql_err)?;
        let total = (d.tracks.len() + d.lists.len() + d.history.len()).max(1) as f32;
        let mut done = 0usize;
        for (i, t) in d.tracks.iter().enumerate() {
            if fail_after == Some(i) {
                return Err(LibraryError::Db("Übernahme abgebrochen (Test)".into()));
            }
            sqlite::put_track(&tx, t)?;
            done += 1;
            if done.is_multiple_of(500) {
                progress(done as f32 / total);
            }
        }
        let mut dangling = 0;
        for l in &d.lists {
            sqlite::put_list(&tx, l)?;
            let missing: Vec<u64> = l
                .tracks
                .iter()
                .copied()
                .filter(|t| !known.contains(t))
                .collect();
            if !missing.is_empty() {
                dangling += missing.len();
                tracing::warn!(
                    "Liste {} „{}“: {} Einträge ohne Track",
                    l.id,
                    l.name,
                    missing.len()
                );
                sqlite::add_unreadable(
                    &tx,
                    "list_items",
                    &l.id.to_string(),
                    &serde_json::to_vec(&missing)?,
                    "Track nicht in der Bibliothek",
                )?;
            }
            done += 1;
        }
        for h in &d.history {
            sqlite::add_history(&tx, h)?;
            done += 1;
            if done.is_multiple_of(2000) {
                progress(done as f32 / total);
            }
        }
        sqlite::set_folders(&tx, &d.folders)?;
        for (k, v) in &d.settings {
            sqlite::set_setting(&tx, k, v)?;
        }
        for u in &contents.unreadable {
            tracing::warn!(
                "Alte Bibliothek: Eintrag {} / {} nicht lesbar ({}), aufgehoben in „unreadable“",
                u.source,
                u.key,
                u.reason
            );
            sqlite::add_unreadable(&tx, &u.source, &u.key, &u.bytes, &u.reason)?;
        }
        let got = sqlite::counts(&tx)?;
        if got != expected {
            return Err(LibraryError::Db(format!(
                "Übernahme unvollständig: erwartet {expected:?}, geschrieben {got:?}"
            )));
        }
        tx.commit().map_err(sql_err)?;
        drop(store);
        std::fs::rename(&tmp, sqlite).map_err(sql_err)?;
        progress(1.0);
        Ok(MigrationReport {
            counts: got,
            unreadable: contents.unreadable.len(),
            dangling_list_items: dangling,
            millis: start.elapsed().as_millis(),
        })
    })();
    if result.is_err() {
        cleanup(&tmp);
    }
    result
}

/// Working with the old file after a failed takeover.
pub struct RedbStore {
    db: Database,
}

impl RedbStore {
    /// Open an existing redb library.
    pub fn open(path: &Path) -> Result<Self> {
        let db = Database::create(path).map_err(db_err)?;
        let w = db.begin_write().map_err(db_err)?;
        w.open_table(TRACKS).map_err(db_err)?;
        w.open_table(LISTS).map_err(db_err)?;
        w.open_table(HISTORY).map_err(db_err)?;
        w.open_table(META).map_err(db_err)?;
        w.commit().map_err(db_err)?;
        Ok(Self { db })
    }
}

impl Store for RedbStore {
    fn load(&mut self) -> Result<Loaded> {
        // Same behaviour as before the switch: unreadable entries are left
        // in the file (they are kept by the next takeover).
        let r = self.db.begin_read().map_err(db_err)?;
        let mut out = Loaded::default();
        for item in r
            .open_table(TRACKS)
            .map_err(db_err)?
            .iter()
            .map_err(db_err)?
        {
            let (_, v) = item.map_err(db_err)?;
            if let Ok(t) = serde_json::from_slice::<Track>(v.value()) {
                out.tracks.push(t);
            }
        }
        for item in r
            .open_table(LISTS)
            .map_err(db_err)?
            .iter()
            .map_err(db_err)?
        {
            let (_, v) = item.map_err(db_err)?;
            if let Ok(l) = serde_json::from_slice::<TrackList>(v.value()) {
                out.lists.push(l);
            }
        }
        for item in r
            .open_table(HISTORY)
            .map_err(db_err)?
            .iter()
            .map_err(db_err)?
        {
            let (k, v) = item.map_err(db_err)?;
            out.history.push(HistoryEntry {
                played_at_ms: k.value() / 1000,
                track: v.value(),
            });
        }
        for item in r.open_table(META).map_err(db_err)?.iter().map_err(db_err)? {
            let (k, v) = item.map_err(db_err)?;
            let Ok(s) = std::str::from_utf8(v.value()) else {
                continue;
            };
            if k.value() == "folders" {
                out.folders = serde_json::from_str(s).unwrap_or_default();
            } else {
                out.settings.insert(k.value().to_string(), s.to_string());
            }
        }
        out.lists.sort_by_key(|l| l.id);
        Ok(out)
    }

    fn apply(&mut self, ops: &[WriteOp]) -> Result<()> {
        let mut w = self.db.begin_write().map_err(db_err)?;
        w.set_durability(redb::Durability::Eventual);
        {
            let mut tracks = w.open_table(TRACKS).map_err(db_err)?;
            let mut lists = w.open_table(LISTS).map_err(db_err)?;
            let mut history = w.open_table(HISTORY).map_err(db_err)?;
            let mut meta = w.open_table(META).map_err(db_err)?;
            for op in crate::store::flatten(ops) {
                match op {
                    WriteOp::PutTracks(ts) => {
                        for t in ts {
                            tracks
                                .insert(t.id, serde_json::to_vec(t)?.as_slice())
                                .map_err(db_err)?;
                        }
                    }
                    WriteOp::DeleteTracks(ids) => {
                        for id in ids {
                            tracks.remove(*id).map_err(db_err)?;
                        }
                    }
                    WriteOp::PutList(l) => {
                        lists
                            .insert(l.id, serde_json::to_vec(l)?.as_slice())
                            .map_err(db_err)?;
                    }
                    WriteOp::DeleteList(id) => {
                        lists.remove(*id).map_err(db_err)?;
                    }
                    WriteOp::AddHistory(h) => {
                        let mut key = h.played_at_ms * 1000;
                        while history.get(key).map_err(db_err)?.is_some() {
                            key += 1;
                        }
                        history.insert(key, h.track).map_err(db_err)?;
                    }
                    WriteOp::SetSetting(k, v) => {
                        meta.insert(k.as_str(), v.as_bytes()).map_err(db_err)?;
                    }
                    WriteOp::SetFolders(f) => {
                        meta.insert("folders", serde_json::to_vec(f)?.as_slice())
                            .map_err(db_err)?;
                    }
                    // Newer data is only kept in SQLite (the old file is only used
                    // until the takeover works).
                    WriteOp::PutListFolder(_)
                    | WriteOp::DeleteListFolder(_)
                    | WriteOp::PutSmart(_)
                    | WriteOp::DeleteSmart(_)
                    | WriteOp::AddHistoryBreak(_)
                    | WriteOp::PutVolume(_) => {}
                    WriteOp::RetargetHistory { from, to } => {
                        let keys: Vec<u64> = history
                            .iter()
                            .map_err(db_err)?
                            .filter_map(|e| e.ok())
                            .filter(|(_, v)| from.contains(&v.value()))
                            .map(|(k, _)| k.value())
                            .collect();
                        for k in keys {
                            history.insert(k, *to).map_err(db_err)?;
                        }
                    }
                    WriteOp::Batch(_) => {}
                }
            }
        }
        w.commit().map_err(db_err)
    }

    fn backup_to(&mut self, _to: &Path) -> Result<()> {
        Err(LibraryError::Db(
            "Sicherung erst nach der Übernahme nach SQLite möglich".into(),
        ))
    }
}
