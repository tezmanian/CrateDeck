//! SQLite storage of the library (`library.sqlite`).
//!
//! Real tables instead of JSON documents, so the file can be read with
//! standard tools (e.g. DB Browser for SQLite). The schema version is kept in
//! `PRAGMA user_version`; [`MIGRATIONS`] is a numbered list of steps that
//! brings an older database up to date. A database written by a *newer*
//! CrateDeck (higher version) is opened read-only and never changed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction};

use crate::store::{Loaded, Store, WriteOp};
use crate::{
    GridSource, HistoryEntry, HotCue, LibraryError, ListKind, Result, Track, TrackList, HOT_CUES,
};

/// Schema steps; step `i` brings `user_version` from `i` to `i + 1`.
pub const MIGRATIONS: &[&str] = &[
    // 1: the tables.
    "
    CREATE TABLE tracks (
        id               INTEGER PRIMARY KEY,
        path             TEXT    NOT NULL,
        title            TEXT    NOT NULL DEFAULT '',
        artist           TEXT    NOT NULL DEFAULT '',
        album            TEXT    NOT NULL DEFAULT '',
        genre            TEXT    NOT NULL DEFAULT '',
        comment          TEXT    NOT NULL DEFAULT '',
        bpm              REAL    NOT NULL DEFAULT 0,
        musical_key      TEXT    NOT NULL DEFAULT '',
        duration         REAL    NOT NULL DEFAULT 0,
        grid_offset      REAL    NOT NULL DEFAULT 0,
        cue_point        REAL    NOT NULL DEFAULT 0,
        analyzed         INTEGER NOT NULL DEFAULT 0,
        added            INTEGER NOT NULL DEFAULT 0,
        play_count       INTEGER NOT NULL DEFAULT 0,
        last_played      INTEGER,
        file_size        INTEGER NOT NULL DEFAULT 0,
        rating           INTEGER NOT NULL DEFAULT 0,
        stems_cached     INTEGER NOT NULL DEFAULT 0,
        stems_source     TEXT    NOT NULL DEFAULT '',
        loudness         REAL,
        grid_source      TEXT    NOT NULL DEFAULT 'auto',
        grid_locked      INTEGER NOT NULL DEFAULT 0,
        auto_bpm         REAL,
        auto_grid_offset REAL,
        audible_start    REAL,
        audible_end      REAL,
        mix_in           REAL,
        mix_in_manual    INTEGER NOT NULL DEFAULT 0,
        mix_out          REAL,
        mix_out_manual   INTEGER NOT NULL DEFAULT 0,
        extra            TEXT    NOT NULL DEFAULT '{}'
    );
    CREATE UNIQUE INDEX tracks_path ON tracks(path);
    CREATE TABLE hot_cues (
        track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        slot     INTEGER NOT NULL,
        position REAL    NOT NULL,
        color    INTEGER NOT NULL,
        label    TEXT    NOT NULL DEFAULT '',
        PRIMARY KEY (track_id, slot)
    );
    CREATE TABLE grid_markers (
        track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        auto     INTEGER NOT NULL,
        nr       INTEGER NOT NULL,
        time     REAL    NOT NULL,
        beat     INTEGER NOT NULL,
        bpm      REAL    NOT NULL,
        PRIMARY KEY (track_id, auto, nr)
    );
    CREATE TABLE lists (
        id         INTEGER PRIMARY KEY,
        name       TEXT    NOT NULL,
        kind       TEXT    NOT NULL,
        sort_order INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE list_items (
        list_id  INTEGER NOT NULL REFERENCES lists(id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        PRIMARY KEY (list_id, position)
    );
    CREATE TABLE history (
        id           INTEGER PRIMARY KEY AUTOINCREMENT,
        played_at_ms INTEGER NOT NULL,
        track_id     INTEGER NOT NULL
    );
    CREATE TABLE folders (
        path     TEXT    PRIMARY KEY,
        position INTEGER NOT NULL
    );
    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    ",
    // 2: lookups by list entry / history time, and a place for entries an
    //    old library could not read (kept, never thrown away).
    "
    CREATE INDEX list_items_track ON list_items(track_id);
    CREATE INDEX history_played ON history(played_at_ms);
    CREATE TABLE unreadable (
        id     INTEGER PRIMARY KEY AUTOINCREMENT,
        source TEXT NOT NULL,
        key    TEXT NOT NULL,
        bytes  BLOB NOT NULL,
        reason TEXT NOT NULL DEFAULT ''
    );
    ",
    // 3: more track columns (year, colour, file format, bitrate).
    "
    ALTER TABLE tracks ADD COLUMN year        INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE tracks ADD COLUMN color       INTEGER;
    ALTER TABLE tracks ADD COLUMN file_format TEXT    NOT NULL DEFAULT '';
    ALTER TABLE tracks ADD COLUMN bitrate     INTEGER NOT NULL DEFAULT 0;
    ",
    // 4: playlist folders, folder links of crates, smart playlists, history
    //    session starts, drives of the music folders.
    "
    CREATE TABLE list_folders (
        id         INTEGER PRIMARY KEY,
        name       TEXT    NOT NULL,
        parent     INTEGER,
        sort_order INTEGER NOT NULL DEFAULT 0
    );
    ALTER TABLE lists ADD COLUMN folder_id     INTEGER;
    ALTER TABLE lists ADD COLUMN linked_folder TEXT;
    CREATE TABLE smart_lists (
        id          INTEGER PRIMARY KEY,
        name        TEXT    NOT NULL,
        folder_id   INTEGER,
        rules       TEXT    NOT NULL,
        match_any   INTEGER NOT NULL DEFAULT 0,
        sort_column TEXT,
        ascending   INTEGER NOT NULL DEFAULT 1,
        max_tracks  INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE history_breaks (
        at_ms INTEGER PRIMARY KEY
    );
    CREATE TABLE volumes (
        root      TEXT PRIMARY KEY,
        volume_id TEXT NOT NULL,
        label     TEXT NOT NULL DEFAULT '',
        relative  TEXT NOT NULL DEFAULT ''
    );
    ",
    // 5: phrases, vocal regions, small overview waveform.
    "
    CREATE TABLE phrases (
        track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        nr        INTEGER NOT NULL,
        start_sec REAL NOT NULL,
        end_sec   REAL NOT NULL,
        kind      TEXT NOT NULL,
        PRIMARY KEY (track_id, nr)
    );
    CREATE TABLE vocal_regions (
        track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        nr        INTEGER NOT NULL,
        start_sec REAL NOT NULL,
        end_sec   REAL NOT NULL,
        PRIMARY KEY (track_id, nr)
    );
    CREATE TABLE track_extras (
        track_id     INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
        vocals_known INTEGER NOT NULL DEFAULT 0,
        overview     BLOB
    );
    ",
];

/// Current schema version of this build.
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// Number of rows per kind (for checks after a takeover, backup lists).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Tracks.
    pub tracks: u64,
    /// Playlists and crates.
    pub lists: u64,
    /// Entries in playlists and crates.
    pub list_items: u64,
    /// Hot cues.
    pub hot_cues: u64,
    /// Grid markers (current and analysed).
    pub markers: u64,
    /// History entries.
    pub history: u64,
}

pub(crate) fn sql_err<E: std::fmt::Display>(e: E) -> LibraryError {
    LibraryError::Db(e.to_string())
}

/// The SQLite store.
pub struct SqliteStore {
    conn: Connection,
    path: PathBuf,
    /// Written by a newer CrateDeck: opened read-only (schema version).
    pub newer_schema: Option<i64>,
}

fn user_version(conn: &Connection) -> Result<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(sql_err)
}

/// Bring a database from its `user_version` up to `target` (one
/// transaction per step).
pub(crate) fn migrate_to(conn: &mut Connection, target: i64) -> Result<()> {
    let from = user_version(conn)?;
    for (i, sql) in MIGRATIONS.iter().enumerate() {
        let v = i as i64 + 1;
        if v <= from || v > target {
            continue;
        }
        let tx = conn.transaction().map_err(sql_err)?;
        tx.execute_batch(sql).map_err(sql_err)?;
        tx.pragma_update(None, "user_version", v).map_err(sql_err)?;
        tx.commit().map_err(sql_err)?;
    }
    Ok(())
}

impl SqliteStore {
    /// Open or create `path`. A database from a newer version is opened
    /// read-only (see [`SqliteStore::newer_schema`]).
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with(path, true)
    }

    /// `wal = false` keeps the rollback journal (used while taking over an
    /// old library into a temporary file that is renamed afterwards).
    pub(crate) fn open_with(path: &Path, wal: bool) -> Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut conn = Connection::open(path).map_err(sql_err)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(sql_err)?;
        let v = user_version(&conn)?;
        if v > SCHEMA_VERSION {
            drop(conn);
            let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(sql_err)?;
            return Ok(Self {
                conn,
                path: path.to_path_buf(),
                newer_schema: Some(v),
            });
        }
        if wal {
            conn.pragma_update(None, "journal_mode", "WAL")
                .map_err(sql_err)?;
            conn.pragma_update(None, "synchronous", "NORMAL")
                .map_err(sql_err)?;
        }
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(sql_err)?;
        migrate_to(&mut conn, SCHEMA_VERSION)?;
        Ok(Self {
            conn,
            path: path.to_path_buf(),
            newer_schema: None,
        })
    }

    /// File of the database.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The connection (tests, takeover).
    pub(crate) fn conn(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// Number of rows per kind.
    pub fn counts(&self) -> Result<Counts> {
        counts(&self.conn)
    }
}

/// Number of rows per kind in a database.
pub(crate) fn counts(c: &Connection) -> Result<Counts> {
    let n = |sql: &str| -> Result<u64> {
        c.query_row(sql, [], |r| r.get::<_, i64>(0))
            .map(|v| v as u64)
            .map_err(sql_err)
    };
    Ok(Counts {
        tracks: n("SELECT COUNT(*) FROM tracks")?,
        lists: n("SELECT COUNT(*) FROM lists")?,
        list_items: n("SELECT COUNT(*) FROM list_items")?,
        hot_cues: n("SELECT COUNT(*) FROM hot_cues")?,
        markers: n("SELECT COUNT(*) FROM grid_markers")?,
        history: n("SELECT COUNT(*) FROM history")?,
    })
}

/// Number of tracks in a database file (opened read-only; backup lists).
pub fn track_count(path: &Path) -> Option<u64> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    c.query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get::<_, i64>(0))
        .ok()
        .map(|v| v as u64)
}

fn source_str(s: GridSource) -> &'static str {
    match s {
        GridSource::Auto => "auto",
        GridSource::Imported => "imported",
        GridSource::Manual => "manual",
    }
}

fn source_from(s: &str) -> GridSource {
    match s {
        "imported" => GridSource::Imported,
        "manual" => GridSource::Manual,
        _ => GridSource::Auto,
    }
}

fn kind_str(k: ListKind) -> &'static str {
    match k {
        ListKind::Playlist => "playlist",
        ListKind::Crate => "crate",
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Write one track with its cues and markers.
pub(crate) fn put_track(tx: &Transaction, t: &Track) -> Result<()> {
    let mut st = tx
        .prepare_cached(
            "INSERT INTO tracks (id, path, title, artist, album, genre, comment, bpm,
                musical_key, duration, grid_offset, cue_point, analyzed, added, play_count,
                last_played, file_size, rating, stems_cached, stems_source, loudness,
                grid_source, grid_locked, auto_bpm, auto_grid_offset, audible_start,
                audible_end, mix_in, mix_in_manual, mix_out, mix_out_manual, year, color,
                file_format, bitrate)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31,
                ?32, ?33, ?34, ?35)
             ON CONFLICT(id) DO UPDATE SET path = excluded.path, title = excluded.title,
                artist = excluded.artist, album = excluded.album, genre = excluded.genre,
                comment = excluded.comment, bpm = excluded.bpm,
                musical_key = excluded.musical_key, duration = excluded.duration,
                grid_offset = excluded.grid_offset, cue_point = excluded.cue_point,
                analyzed = excluded.analyzed, added = excluded.added,
                play_count = excluded.play_count, last_played = excluded.last_played,
                file_size = excluded.file_size, rating = excluded.rating,
                stems_cached = excluded.stems_cached, stems_source = excluded.stems_source,
                loudness = excluded.loudness, grid_source = excluded.grid_source,
                grid_locked = excluded.grid_locked, auto_bpm = excluded.auto_bpm,
                auto_grid_offset = excluded.auto_grid_offset,
                audible_start = excluded.audible_start, audible_end = excluded.audible_end,
                mix_in = excluded.mix_in, mix_in_manual = excluded.mix_in_manual,
                mix_out = excluded.mix_out, mix_out_manual = excluded.mix_out_manual,
                year = excluded.year, color = excluded.color,
                file_format = excluded.file_format, bitrate = excluded.bitrate",
        )
        .map_err(sql_err)?;
    st.execute(params![
        t.id as i64,
        path_str(&t.path),
        t.title,
        t.artist,
        t.album,
        t.genre,
        t.comment,
        t.bpm,
        t.key,
        t.duration,
        t.grid_offset,
        t.cue_point,
        t.analyzed,
        t.added as i64,
        t.play_count as i64,
        t.last_played.map(|v| v as i64),
        t.file_size as i64,
        t.rating as i64,
        t.stems_cached,
        t.stems_source,
        t.loudness,
        source_str(t.grid_source),
        t.grid_locked,
        t.auto_grid.map(|g| g.0),
        t.auto_grid.map(|g| g.1),
        t.audible.map(|a| a.0),
        t.audible.map(|a| a.1),
        t.mix_in,
        t.mix_in_manual,
        t.mix_out,
        t.mix_out_manual,
        t.year as i64,
        t.color.map(|c| c as i64),
        t.file_format,
        t.bitrate as i64,
    ])
    .map_err(sql_err)?;
    let id = t.id as i64;
    tx.prepare_cached("DELETE FROM hot_cues WHERE track_id = ?1")
        .and_then(|mut s| s.execute([id]))
        .map_err(sql_err)?;
    tx.prepare_cached("DELETE FROM grid_markers WHERE track_id = ?1")
        .and_then(|mut s| s.execute([id]))
        .map_err(sql_err)?;
    let mut cue = tx
        .prepare_cached(
            "INSERT INTO hot_cues (track_id, slot, position, color, label)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .map_err(sql_err)?;
    for (slot, h) in t.hot_cues.iter().enumerate() {
        if let Some(h) = h {
            cue.execute(params![
                id,
                slot as i64,
                h.position,
                h.color as i64,
                h.label
            ])
            .map_err(sql_err)?;
        }
    }
    let mut mk = tx
        .prepare_cached(
            "INSERT INTO grid_markers (track_id, auto, nr, time, beat, bpm)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .map_err(sql_err)?;
    for (auto, list) in [(false, &t.grid), (true, &t.auto_markers)] {
        for (nr, m) in list.iter().enumerate() {
            mk.execute(params![id, auto, nr as i64, m.time, m.beat, m.bpm])
                .map_err(sql_err)?;
        }
    }
    put_extras(tx, t)
}

/// Phrases, vocal regions and the overview of a track.
fn put_extras(tx: &Transaction, t: &Track) -> Result<()> {
    let id = t.id as i64;
    for table in ["phrases", "vocal_regions", "track_extras"] {
        tx.prepare_cached(&format!("DELETE FROM {table} WHERE track_id = ?1"))
            .and_then(|mut s| s.execute([id]))
            .map_err(sql_err)?;
    }
    if !t.phrases.is_empty() {
        let mut st = tx
            .prepare_cached(
                "INSERT INTO phrases (track_id, nr, start_sec, end_sec, kind)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(sql_err)?;
        for (nr, p) in t.phrases.iter().enumerate() {
            st.execute(params![id, nr as i64, p.start, p.end, p.kind.as_str()])
                .map_err(sql_err)?;
        }
    }
    if let Some(v) = &t.vocals {
        let mut st = tx
            .prepare_cached(
                "INSERT INTO vocal_regions (track_id, nr, start_sec, end_sec)
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(sql_err)?;
        for (nr, r) in v.iter().enumerate() {
            st.execute(params![id, nr as i64, r.0, r.1])
                .map_err(sql_err)?;
        }
    }
    if t.vocals.is_some() || !t.overview.is_empty() {
        tx.prepare_cached(
            "INSERT INTO track_extras (track_id, vocals_known, overview) VALUES (?1, ?2, ?3)",
        )
        .and_then(|mut s| {
            s.execute(params![
                id,
                t.vocals.is_some(),
                (!t.overview.is_empty()).then_some(&t.overview)
            ])
        })
        .map_err(sql_err)?;
    }
    Ok(())
}

/// Read phrases, vocal regions and overviews into the tracks.
fn load_extras(
    c: &Connection,
    tracks: &mut [Track],
    index: &std::collections::HashMap<u64, usize>,
) -> Result<()> {
    let mut st = c
        .prepare("SELECT track_id, start_sec, end_sec, kind FROM phrases ORDER BY track_id, nr")
        .map_err(sql_err)?;
    let mut rows = st.query([]).map_err(sql_err)?;
    while let Some(r) = rows.next().map_err(sql_err)? {
        let id = r.get::<_, i64>(0).map_err(sql_err)? as u64;
        let Some(&i) = index.get(&id) else { continue };
        let kind: String = r.get(3).map_err(sql_err)?;
        tracks[i].phrases.push(analysis::phrases::Phrase {
            start: r.get(1).map_err(sql_err)?,
            end: r.get(2).map_err(sql_err)?,
            kind: analysis::phrases::PhraseKind::parse(&kind).unwrap_or_default(),
        });
    }
    let mut st = c
        .prepare("SELECT track_id, vocals_known, overview FROM track_extras")
        .map_err(sql_err)?;
    let mut rows = st.query([]).map_err(sql_err)?;
    while let Some(r) = rows.next().map_err(sql_err)? {
        let id = r.get::<_, i64>(0).map_err(sql_err)? as u64;
        let Some(&i) = index.get(&id) else { continue };
        if r.get::<_, bool>(1).map_err(sql_err)? {
            tracks[i].vocals = Some(Vec::new());
        }
        if let Some(o) = r.get::<_, Option<Vec<u8>>>(2).map_err(sql_err)? {
            tracks[i].overview = o;
        }
    }
    let mut st = c
        .prepare("SELECT track_id, start_sec, end_sec FROM vocal_regions ORDER BY track_id, nr")
        .map_err(sql_err)?;
    let mut rows = st.query([]).map_err(sql_err)?;
    while let Some(r) = rows.next().map_err(sql_err)? {
        let id = r.get::<_, i64>(0).map_err(sql_err)? as u64;
        let Some(&i) = index.get(&id) else { continue };
        let reg = (r.get(1).map_err(sql_err)?, r.get(2).map_err(sql_err)?);
        tracks[i].vocals.get_or_insert_with(Vec::new).push(reg);
    }
    Ok(())
}

/// Write a list with its entries (entries of unknown tracks are skipped –
/// they could not be shown anyway). Returns the entries written.
pub(crate) fn put_list(tx: &Transaction, l: &TrackList) -> Result<usize> {
    tx.prepare_cached(
        "INSERT INTO lists (id, name, kind, sort_order, folder_id, linked_folder)
         VALUES (?1, ?2, ?3, ?1, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, kind = excluded.kind,
            folder_id = excluded.folder_id, linked_folder = excluded.linked_folder",
    )
    .and_then(|mut s| {
        s.execute(params![
            l.id as i64,
            l.name,
            kind_str(l.kind),
            l.folder.map(|f| f as i64),
            l.linked.as_deref().map(path_str),
        ])
    })
    .map_err(sql_err)?;
    tx.prepare_cached("DELETE FROM list_items WHERE list_id = ?1")
        .and_then(|mut s| s.execute([l.id as i64]))
        .map_err(sql_err)?;
    let mut st = tx
        .prepare_cached(
            "INSERT INTO list_items (list_id, position, track_id)
             SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM tracks WHERE id = ?3)",
        )
        .map_err(sql_err)?;
    let mut n = 0;
    for (pos, t) in l.tracks.iter().enumerate() {
        n += st
            .execute(params![l.id as i64, pos as i64, *t as i64])
            .map_err(sql_err)?;
    }
    Ok(n)
}

pub(crate) fn add_history(tx: &Transaction, h: &HistoryEntry) -> Result<()> {
    tx.prepare_cached("INSERT INTO history (played_at_ms, track_id) VALUES (?1, ?2)")
        .and_then(|mut s| s.execute(params![h.played_at_ms as i64, h.track as i64]))
        .map_err(sql_err)?;
    Ok(())
}

pub(crate) fn set_setting(tx: &Transaction, key: &str, json: &str) -> Result<()> {
    tx.prepare_cached("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)")
        .and_then(|mut s| s.execute(params![key, json]))
        .map_err(sql_err)?;
    Ok(())
}

pub(crate) fn set_folders(tx: &Transaction, folders: &[PathBuf]) -> Result<()> {
    tx.execute("DELETE FROM folders", []).map_err(sql_err)?;
    let mut st = tx
        .prepare_cached("INSERT OR IGNORE INTO folders (path, position) VALUES (?1, ?2)")
        .map_err(sql_err)?;
    for (i, f) in folders.iter().enumerate() {
        st.execute(params![path_str(f), i as i64])
            .map_err(sql_err)?;
    }
    Ok(())
}

/// Keep an entry an old library could not read.
pub(crate) fn add_unreadable(
    tx: &Transaction,
    source: &str,
    key: &str,
    bytes: &[u8],
    reason: &str,
) -> Result<()> {
    tx.execute(
        "INSERT INTO unreadable (source, key, bytes, reason) VALUES (?1, ?2, ?3, ?4)",
        params![source, key, bytes, reason],
    )
    .map_err(sql_err)?;
    Ok(())
}

/// Apply one change inside a transaction.
pub(crate) fn apply_op(tx: &Transaction, op: &WriteOp) -> Result<()> {
    match op {
        WriteOp::PutTracks(ts) => {
            for t in ts {
                put_track(tx, t)?;
            }
        }
        WriteOp::DeleteTracks(ids) => {
            let mut st = tx
                .prepare_cached("DELETE FROM tracks WHERE id = ?1")
                .map_err(sql_err)?;
            for id in ids {
                st.execute([*id as i64]).map_err(sql_err)?;
            }
        }
        WriteOp::PutList(l) => {
            put_list(tx, l)?;
        }
        WriteOp::DeleteList(id) => {
            tx.execute("DELETE FROM lists WHERE id = ?1", [*id as i64])
                .map_err(sql_err)?;
        }
        WriteOp::AddHistory(h) => add_history(tx, h)?,
        WriteOp::SetSetting(k, v) => set_setting(tx, k, v)?,
        WriteOp::SetFolders(f) => set_folders(tx, f)?,
        WriteOp::PutListFolder(f) => {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO list_folders (id, name, parent, sort_order)
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .and_then(|mut s| {
                s.execute(params![
                    f.id as i64,
                    f.name,
                    f.parent.map(|p| p as i64),
                    f.sort
                ])
            })
            .map_err(sql_err)?;
        }
        WriteOp::DeleteListFolder(id) => {
            tx.execute("DELETE FROM list_folders WHERE id = ?1", [*id as i64])
                .map_err(sql_err)?;
        }
        WriteOp::PutSmart(m) => {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO smart_lists (id, name, folder_id, rules, match_any,
                    sort_column, ascending, max_tracks) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .and_then(|mut s| {
                s.execute(params![
                    m.id as i64,
                    m.name,
                    m.folder.map(|p| p as i64),
                    m.rules,
                    m.match_any,
                    m.sort
                        .map(|c| serde_json::to_string(&c).unwrap_or_default()),
                    m.ascending,
                    m.limit as i64
                ])
            })
            .map_err(sql_err)?;
        }
        WriteOp::DeleteSmart(id) => {
            tx.execute("DELETE FROM smart_lists WHERE id = ?1", [*id as i64])
                .map_err(sql_err)?;
        }
        WriteOp::AddHistoryBreak(at) => {
            tx.execute(
                "INSERT OR IGNORE INTO history_breaks (at_ms) VALUES (?1)",
                [*at as i64],
            )
            .map_err(sql_err)?;
        }
        WriteOp::PutVolume(v) => {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO volumes (root, volume_id, label, relative)
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .and_then(|mut s| {
                s.execute(params![
                    path_str(&v.root),
                    v.volume_id,
                    v.label,
                    path_str(&v.relative)
                ])
            })
            .map_err(sql_err)?;
        }
        WriteOp::RetargetHistory { from, to } => {
            let mut st = tx
                .prepare_cached("UPDATE history SET track_id = ?1 WHERE track_id = ?2")
                .map_err(sql_err)?;
            for f in from {
                st.execute([*to as i64, *f as i64]).map_err(sql_err)?;
            }
        }
        WriteOp::Batch(ops) => {
            for op in ops {
                apply_op(tx, op)?;
            }
        }
    }
    Ok(())
}

/// Read everything from a connection.
pub(crate) fn load_all(c: &Connection) -> Result<Loaded> {
    let mut out = Loaded::default();
    let mut index: HashMap<u64, usize> = HashMap::new();
    {
        let mut st = c
            .prepare(
                "SELECT id, path, title, artist, album, genre, comment, bpm, musical_key,
                    duration, grid_offset, cue_point, analyzed, added, play_count, last_played,
                    file_size, rating, stems_cached, stems_source, loudness, grid_source,
                    grid_locked, auto_bpm, auto_grid_offset, audible_start, audible_end,
                    mix_in, mix_in_manual, mix_out, mix_out_manual, year, color, file_format,
                    bitrate
                 FROM tracks ORDER BY id",
            )
            .map_err(sql_err)?;
        let rows = st
            .query_map([], |r| {
                let pair = |a: Option<f64>, b: Option<f64>| a.zip(b);
                Ok(Track {
                    id: r.get::<_, i64>(0)? as u64,
                    path: PathBuf::from(r.get::<_, String>(1)?),
                    title: r.get(2)?,
                    artist: r.get(3)?,
                    album: r.get(4)?,
                    genre: r.get(5)?,
                    comment: r.get(6)?,
                    bpm: r.get(7)?,
                    key: r.get(8)?,
                    duration: r.get(9)?,
                    grid_offset: r.get(10)?,
                    cue_point: r.get(11)?,
                    analyzed: r.get(12)?,
                    added: r.get::<_, i64>(13)? as u64,
                    play_count: r.get::<_, i64>(14)? as u32,
                    last_played: r.get::<_, Option<i64>>(15)?.map(|v| v as u64),
                    file_size: r.get::<_, i64>(16)? as u64,
                    rating: r.get::<_, i64>(17)? as u8,
                    stems_cached: r.get(18)?,
                    stems_source: r.get(19)?,
                    loudness: r.get(20)?,
                    grid_source: source_from(&r.get::<_, String>(21)?),
                    grid_locked: r.get(22)?,
                    auto_grid: pair(r.get(23)?, r.get(24)?),
                    audible: pair(r.get(25)?, r.get(26)?),
                    mix_in: r.get(27)?,
                    mix_in_manual: r.get(28)?,
                    mix_out: r.get(29)?,
                    mix_out_manual: r.get(30)?,
                    year: r.get::<_, i64>(31)? as u32,
                    color: r.get::<_, Option<i64>>(32)?.map(|c| c as u32),
                    file_format: r.get(33)?,
                    bitrate: r.get::<_, i64>(34)? as u32,
                    ..Default::default()
                })
            })
            .map_err(sql_err)?;
        for t in rows {
            let t = t.map_err(sql_err)?;
            index.insert(t.id, out.tracks.len());
            out.tracks.push(t);
        }
    }
    {
        let mut st = c
            .prepare("SELECT track_id, slot, position, color, label FROM hot_cues")
            .map_err(sql_err)?;
        let mut rows = st.query([]).map_err(sql_err)?;
        while let Some(r) = rows.next().map_err(sql_err)? {
            let id = r.get::<_, i64>(0).map_err(sql_err)? as u64;
            let slot = r.get::<_, i64>(1).map_err(sql_err)? as usize;
            if let (Some(&i), true) = (index.get(&id), slot < HOT_CUES) {
                out.tracks[i].hot_cues[slot] = Some(HotCue {
                    position: r.get(2).map_err(sql_err)?,
                    color: r.get::<_, i64>(3).map_err(sql_err)? as u32,
                    label: r.get(4).map_err(sql_err)?,
                });
            }
        }
    }
    {
        let mut st = c
            .prepare(
                "SELECT track_id, auto, time, beat, bpm FROM grid_markers
                 ORDER BY track_id, auto, nr",
            )
            .map_err(sql_err)?;
        let mut rows = st.query([]).map_err(sql_err)?;
        while let Some(r) = rows.next().map_err(sql_err)? {
            let id = r.get::<_, i64>(0).map_err(sql_err)? as u64;
            let Some(&i) = index.get(&id) else { continue };
            let m = analysis::grid::GridMarker {
                time: r.get(2).map_err(sql_err)?,
                beat: r.get(3).map_err(sql_err)?,
                bpm: r.get(4).map_err(sql_err)?,
            };
            if r.get::<_, bool>(1).map_err(sql_err)? {
                out.tracks[i].auto_markers.push(m);
            } else {
                out.tracks[i].grid.push(m);
            }
        }
    }
    load_extras(c, &mut out.tracks, &index)?;
    {
        let mut st = c
            .prepare(
                "SELECT id, name, kind, folder_id, linked_folder FROM lists ORDER BY sort_order, id",
            )
            .map_err(sql_err)?;
        let rows = st
            .query_map([], |r| {
                Ok(TrackList {
                    id: r.get::<_, i64>(0)? as u64,
                    name: r.get(1)?,
                    kind: if r.get::<_, String>(2)? == "crate" {
                        ListKind::Crate
                    } else {
                        ListKind::Playlist
                    },
                    tracks: Vec::new(),
                    folder: r.get::<_, Option<i64>>(3)?.map(|v| v as u64),
                    linked: r.get::<_, Option<String>>(4)?.map(PathBuf::from),
                })
            })
            .map_err(sql_err)?;
        for l in rows {
            out.lists.push(l.map_err(sql_err)?);
        }
        let li: HashMap<u64, usize> = out
            .lists
            .iter()
            .enumerate()
            .map(|(i, l)| (l.id, i))
            .collect();
        let mut st = c
            .prepare("SELECT list_id, track_id FROM list_items ORDER BY list_id, position")
            .map_err(sql_err)?;
        let mut rows = st.query([]).map_err(sql_err)?;
        while let Some(r) = rows.next().map_err(sql_err)? {
            let l = r.get::<_, i64>(0).map_err(sql_err)? as u64;
            if let Some(&i) = li.get(&l) {
                out.lists[i]
                    .tracks
                    .push(r.get::<_, i64>(1).map_err(sql_err)? as u64);
            }
        }
    }
    {
        let mut st = c
            .prepare("SELECT played_at_ms, track_id FROM history ORDER BY id")
            .map_err(sql_err)?;
        let rows = st
            .query_map([], |r| {
                Ok(HistoryEntry {
                    played_at_ms: r.get::<_, i64>(0)? as u64,
                    track: r.get::<_, i64>(1)? as u64,
                })
            })
            .map_err(sql_err)?;
        for h in rows {
            out.history.push(h.map_err(sql_err)?);
        }
    }
    {
        let mut st = c
            .prepare("SELECT path FROM folders ORDER BY position")
            .map_err(sql_err)?;
        let rows = st
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(sql_err)?;
        for p in rows {
            out.folders.push(PathBuf::from(p.map_err(sql_err)?));
        }
        let mut st = c
            .prepare("SELECT key, value FROM settings")
            .map_err(sql_err)?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(sql_err)?;
        for kv in rows {
            let (k, v) = kv.map_err(sql_err)?;
            out.settings.insert(k, v);
        }
    }
    load_more(c, &mut out)?;
    Ok(out)
}

/// Playlist folders, smart playlists, history breaks, drives.
fn load_more(c: &Connection, out: &mut Loaded) -> Result<()> {
    let mut st = c
        .prepare("SELECT id, name, parent, sort_order FROM list_folders ORDER BY sort_order, id")
        .map_err(sql_err)?;
    let rows = st
        .query_map([], |r| {
            Ok(crate::ListFolder {
                id: r.get::<_, i64>(0)? as u64,
                name: r.get(1)?,
                parent: r.get::<_, Option<i64>>(2)?.map(|v| v as u64),
                sort: r.get(3)?,
            })
        })
        .map_err(sql_err)?;
    for f in rows {
        out.list_folders.push(f.map_err(sql_err)?);
    }
    let mut st = c
        .prepare(
            "SELECT id, name, folder_id, rules, match_any, sort_column, ascending, max_tracks
             FROM smart_lists ORDER BY id",
        )
        .map_err(sql_err)?;
    let rows = st
        .query_map([], |r| {
            Ok(crate::SmartList {
                id: r.get::<_, i64>(0)? as u64,
                name: r.get(1)?,
                folder: r.get::<_, Option<i64>>(2)?.map(|v| v as u64),
                rules: r.get(3)?,
                match_any: r.get(4)?,
                sort: r
                    .get::<_, Option<String>>(5)?
                    .and_then(|s| serde_json::from_str(&s).ok()),
                ascending: r.get(6)?,
                limit: r.get::<_, i64>(7)? as usize,
            })
        })
        .map_err(sql_err)?;
    for m in rows {
        out.smart.push(m.map_err(sql_err)?);
    }
    let mut st = c
        .prepare("SELECT at_ms FROM history_breaks ORDER BY at_ms")
        .map_err(sql_err)?;
    let rows = st.query_map([], |r| r.get::<_, i64>(0)).map_err(sql_err)?;
    for b in rows {
        out.history_breaks.push(b.map_err(sql_err)? as u64);
    }
    let mut st = c
        .prepare("SELECT root, volume_id, label, relative FROM volumes")
        .map_err(sql_err)?;
    let rows = st
        .query_map([], |r| {
            Ok(crate::VolumeRecord {
                root: PathBuf::from(r.get::<_, String>(0)?),
                volume_id: r.get(1)?,
                label: r.get(2)?,
                relative: PathBuf::from(r.get::<_, String>(3)?),
            })
        })
        .map_err(sql_err)?;
    for v in rows {
        out.volumes.push(v.map_err(sql_err)?);
    }
    Ok(())
}

/// Entries kept in the `unreadable` table: (source, key, bytes).
pub fn unreadable(path: &Path) -> Result<Vec<(String, String, Vec<u8>)>> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(sql_err)?;
    let mut st = c
        .prepare("SELECT source, key, bytes FROM unreadable ORDER BY id")
        .map_err(sql_err)?;
    let rows = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(sql_err)?;
    rows.collect::<std::result::Result<_, _>>().map_err(sql_err)
}

/// Copy a database consistently (`VACUUM INTO`, works while it is in use).
pub(crate) fn vacuum_into(c: &Connection, to: &Path) -> Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(sql_err)?;
    }
    if to.exists() {
        std::fs::remove_file(to).map_err(sql_err)?;
    }
    c.execute("VACUUM INTO ?1", [path_str(to)])
        .map_err(sql_err)?;
    Ok(())
}

impl Store for SqliteStore {
    fn load(&mut self) -> Result<Loaded> {
        load_all(&self.conn)
    }

    fn apply(&mut self, ops: &[WriteOp]) -> Result<()> {
        if self.newer_schema.is_some() {
            return Err(LibraryError::Db(
                "Bibliothek einer neueren Version – nur Lesen".into(),
            ));
        }
        let tx = self.conn.transaction().map_err(sql_err)?;
        for op in ops {
            apply_op(&tx, op)?;
        }
        tx.commit().map_err(sql_err)
    }

    fn backup_to(&mut self, to: &Path) -> Result<()> {
        vacuum_into(&self.conn, to)
    }
}

/// A setting stored in a database file (read-only; e.g. a backup).
pub fn read_setting(path: &Path, key: &str) -> Option<String> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    c.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get(0)
    })
    .optional()
    .ok()?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HotCue, HOT_CUE_COLORS};

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cratedeck_sql_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn track(id: u64) -> Track {
        let mut t = Track {
            id,
            path: PathBuf::from(format!("/music/{id}.mp3")),
            title: format!("T{id}"),
            bpm: 120.0 + id as f64 * 0.01,
            ..Default::default()
        };
        t.hot_cues[1] = Some(HotCue {
            position: 3.5,
            color: HOT_CUE_COLORS[1],
            label: "drop".into(),
        });
        t.grid = vec![
            analysis::grid::GridMarker {
                time: 0.1,
                beat: 0,
                bpm: 120.0,
            },
            analysis::grid::GridMarker {
                time: 16.1,
                beat: 32,
                bpm: 122.0,
            },
        ];
        t
    }

    #[test]
    fn deleting_a_track_cascades_and_keeps_list_order() {
        let d = tmp("cascade");
        let mut s = SqliteStore::open(&d.join("l.sqlite")).unwrap();
        let list = TrackList {
            id: 100,
            name: "Set".into(),
            kind: ListKind::Playlist,
            tracks: vec![2, 1, 2, 3, 2],
            ..Default::default()
        };
        s.apply(&[
            WriteOp::PutTracks(vec![track(1), track(2), track(3)]),
            WriteOp::PutList(list.clone()),
        ])
        .unwrap();
        let c = s.counts().unwrap();
        assert_eq!(
            (c.tracks, c.hot_cues, c.markers, c.list_items),
            (3, 3, 6, 5)
        );
        assert_eq!(
            s.load().unwrap().lists[0].tracks,
            list.tracks,
            "order, repeats"
        );
        s.apply(&[WriteOp::DeleteTracks(vec![2])]).unwrap();
        let c = s.counts().unwrap();
        assert_eq!(
            (c.tracks, c.hot_cues, c.markers, c.list_items),
            (2, 2, 4, 2)
        );
        assert_eq!(s.load().unwrap().lists[0].tracks, vec![1, 3]);
    }

    #[test]
    fn older_schema_is_upgraded_newer_is_left_alone() {
        let d = tmp("schema");
        let p = d.join("l.sqlite");
        {
            // A database of schema 1 with a track in it.
            let mut c = Connection::open(&p).unwrap();
            migrate_to(&mut c, 1).unwrap();
            c.execute(
                "INSERT INTO tracks (id, path, title) VALUES (5, '/a.mp3', 'Old')",
                [],
            )
            .unwrap();
        }
        let mut s = SqliteStore::open(&p).unwrap();
        assert_eq!(user_version(&s.conn).unwrap(), SCHEMA_VERSION);
        assert_eq!(s.load().unwrap().tracks[0].title, "Old");
        drop(s);
        // Written by a newer version: read-only, nothing changes.
        {
            let c = Connection::open(&p).unwrap();
            c.pragma_update(None, "user_version", SCHEMA_VERSION + 3)
                .unwrap();
        }
        let before = std::fs::read(&p).unwrap();
        let mut s = SqliteStore::open(&p).unwrap();
        assert_eq!(s.newer_schema, Some(SCHEMA_VERSION + 3));
        assert_eq!(s.load().unwrap().tracks.len(), 1, "still readable");
        assert!(s.apply(&[WriteOp::DeleteTracks(vec![5])]).is_err());
        drop(s);
        assert_eq!(std::fs::read(&p).unwrap(), before, "file untouched");
    }

    #[test]
    fn every_field_round_trips() {
        let d = tmp("fields");
        let mut s = SqliteStore::open(&d.join("l.sqlite")).unwrap();
        let mut t = track(9);
        t.artist = "Ärtist".into();
        t.album = "Al".into();
        t.genre = "House".into();
        t.comment = "c".into();
        t.key = "8A".into();
        t.duration = 301.25;
        t.grid_offset = 0.123;
        t.cue_point = 1.5;
        t.analyzed = true;
        t.added = 1_700_000_000;
        t.play_count = 7;
        t.last_played = Some(1_700_000_500);
        t.file_size = 12_345_678;
        t.rating = 4;
        t.stems_cached = true;
        t.stems_source = "KI: htdemucs".into();
        t.loudness = Some(-9.25);
        t.grid_source = GridSource::Manual;
        t.grid_locked = true;
        t.auto_grid = Some((121.5, 0.2));
        t.audible = Some((0.5, 299.0));
        t.mix_in = Some(8.0);
        t.mix_in_manual = true;
        t.mix_out = Some(280.0);
        t.year = 2024;
        t.color = Some(0x00ff88);
        t.file_format = "FLAC".into();
        t.bitrate = 1411;
        t.auto_markers = t.grid.clone();
        s.apply(&[WriteOp::PutTracks(vec![t.clone()])]).unwrap();
        assert_eq!(s.load().unwrap().tracks, vec![t]);
    }
}
