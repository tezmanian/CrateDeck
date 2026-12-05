//! Taking old redb libraries over into SQLite, and the SQLite store itself:
//! completeness (field by field), unreadable entries, interrupted
//! takeovers, a failing takeover, and speed.

use std::path::{Path, PathBuf};

use library::legacy::{self, RedbStore};
use library::store::{Store, WriteOp};
use library::{
    HistoryEntry, HotCue, Library, ListKind, StorageNotice, Track, TrackList, HOT_CUE_COLORS,
};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cratedeck_takeover_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Everything in the redb file must be in the library afterwards.
fn assert_same(expected: &legacy::RedbContents, lib: &Library) {
    let mut tracks = expected.data.tracks.clone();
    for t in &mut tracks {
        t.update_search_text();
    }
    tracks.sort_by_key(|t| t.id);
    assert_eq!(lib.tracks(), tracks.as_slice(), "tracks, field by field");
    assert_eq!(
        lib.lists(),
        expected.data.lists.as_slice(),
        "lists in order"
    );
    assert_eq!(lib.history(), expected.data.history.as_slice(), "history");
    assert_eq!(lib.folders, expected.data.folders, "folders");
    for (k, v) in &expected.data.settings {
        let got: serde_json::Value = lib.setting(k).expect("setting kept");
        assert_eq!(got, serde_json::from_str::<serde_json::Value>(v).unwrap());
    }
}

fn take_over_fixture(version: &str) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(version)
        .join("library.redb");
    let dir = tmp(version);
    let redb = dir.join("library.redb");
    std::fs::copy(&src, &redb).unwrap();
    let expected = legacy::read_redb(&redb).unwrap();
    assert!(expected.unreadable.is_empty());
    let lib = Library::open(&dir.join("library.sqlite")).unwrap();
    let report = lib.takeover_report().expect("taken over").clone();
    assert_eq!(report.counts.tracks, 3);
    assert_eq!(report.counts.history, 2);
    assert_same(&expected, &lib);
    assert!(dir.join("library.sqlite").is_file());
    assert!(
        !redb.exists() && dir.join("library.redb.bak").is_file(),
        "old file kept as .bak"
    );
    drop(lib);
    // Next start: straight from SQLite, same content.
    let again = Library::open(&dir.join("library.sqlite")).unwrap();
    assert!(again.takeover_report().is_none());
    assert_same(&expected, &again);
}

#[test]
fn library_from_0_3_0_is_taken_over_completely() {
    take_over_fixture("v0.3.0");
}

#[test]
fn library_from_0_4_0_is_taken_over_completely() {
    take_over_fixture("v0.4.0");
}

/// A redb library as 0.5 writes it: variable grids, analysed markers, mix
/// points, labelled cues, a playlist with repeats, a crate, history.
fn current_redb(path: &Path) -> Vec<Track> {
    let mut s = RedbStore::open(path).unwrap();
    let marker = |time, beat, bpm| analysis::grid::GridMarker { time, beat, bpm };
    let tracks: Vec<Track> = (1..=4)
        .map(|i| {
            let mut t = Track {
                id: i,
                path: PathBuf::from(format!("C:/Music/Set/{i} – Tëst.mp3")),
                title: format!("Track {i}"),
                artist: "Ärtist".into(),
                bpm: 120.0 + i as f64,
                duration: 300.0,
                audible: Some((0.4, 299.0)),
                mix_in: Some(8.0 * i as f64),
                mix_in_manual: i % 2 == 0,
                mix_out: Some(250.0),
                auto_grid: Some((120.0, 0.1)),
                loudness: Some(-8.5),
                last_played: Some(1_700_000_000),
                ..Default::default()
            };
            t.hot_cues[0] = Some(HotCue {
                position: 1.25,
                color: HOT_CUE_COLORS[0],
                label: "Intro".into(),
            });
            t.hot_cues[7] = Some(HotCue {
                position: 200.0,
                color: 0x123456,
                label: String::new(),
            });
            if i != 3 {
                t.grid = vec![marker(0.1, 0, 120.0), marker(16.1, 32, 122.5)];
                t.auto_markers = vec![marker(0.12, 0, 119.9), marker(16.0, 32, 122.0)];
            }
            t
        })
        .collect();
    s.apply(&[
        WriteOp::PutTracks(tracks.clone()),
        WriteOp::PutList(TrackList {
            id: 10,
            name: "Warm-up".into(),
            kind: ListKind::Playlist,
            tracks: vec![2, 1, 2, 4, 2],
            ..Default::default()
        }),
        WriteOp::PutList(TrackList {
            id: 11,
            name: "Peak".into(),
            kind: ListKind::Crate,
            tracks: vec![3, 1],
            ..Default::default()
        }),
        WriteOp::AddHistory(HistoryEntry {
            played_at_ms: 1_700_000_000_123,
            track: 2,
        }),
        WriteOp::AddHistory(HistoryEntry {
            played_at_ms: 1_700_000_000_123,
            track: 4,
        }),
        WriteOp::SetFolders(vec!["C:/Music".into(), "D:/Promos".into()]),
        WriteOp::SetSetting("automix_queue".into(), "[4,1]".into()),
    ])
    .unwrap();
    tracks
}

#[test]
fn current_redb_library_is_taken_over_field_by_field() {
    let dir = tmp("current");
    let redb = dir.join("library.redb");
    current_redb(&redb);
    let expected = legacy::read_redb(&redb).unwrap();
    // Opening by the old name works the same.
    let lib = Library::open(&redb).unwrap();
    let r = lib.takeover_report().unwrap();
    assert_eq!(
        (r.counts.tracks, r.counts.lists, r.counts.list_items),
        (4, 2, 7)
    );
    assert_eq!(
        (r.counts.hot_cues, r.counts.markers, r.counts.history),
        (8, 12, 2)
    );
    assert_same(&expected, &lib);
    assert_eq!(lib.list(10).unwrap().tracks, vec![2, 1, 2, 4, 2]);
    assert_eq!(lib.setting::<Vec<u64>>("automix_queue"), Some(vec![4, 1]));
}

#[test]
fn unreadable_entries_are_kept_not_dropped() {
    let dir = tmp("unreadable");
    let redb = dir.join("library.redb");
    current_redb(&redb);
    let garbage = b"{\"id\": 99, \"title\": [broken".to_vec();
    {
        let db = redb::Database::create(&redb).unwrap();
        let w = db.begin_write().unwrap();
        {
            let def: redb::TableDefinition<u64, &[u8]> = redb::TableDefinition::new("tracks");
            let mut t = w.open_table(def).unwrap();
            t.insert(99u64, garbage.as_slice()).unwrap();
        }
        w.commit().unwrap();
    }
    let lib = Library::open(&redb).unwrap();
    assert_eq!(lib.takeover_report().unwrap().unreadable, 1);
    assert_eq!(lib.len(), 4);
    drop(lib);
    let kept = library::sqlite::unreadable(&dir.join("library.sqlite")).unwrap();
    assert_eq!(
        kept,
        vec![("tracks".to_string(), "99".to_string(), garbage)]
    );
}

#[test]
fn an_interrupted_takeover_leaves_nothing_half_written() {
    let dir = tmp("abort");
    let redb = dir.join("library.redb");
    current_redb(&redb);
    let before = std::fs::read(&redb).unwrap();
    let sqlite = dir.join("library.sqlite");
    assert!(legacy::migrate_failing_after(&redb, &sqlite, 2).is_err());
    let left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, vec!["library.redb".to_string()], "no half database");
    assert_eq!(std::fs::read(&redb).unwrap(), before, "old file untouched");
    // The next start takes it over completely.
    let lib = Library::open(&sqlite).unwrap();
    assert_eq!(lib.len(), 4);
}

#[test]
fn a_failed_takeover_keeps_working_with_the_old_file() {
    let dir = tmp("fallback");
    let redb = dir.join("library.redb");
    current_redb(&redb);
    // The temporary file cannot be created (a folder is in the way).
    std::fs::create_dir_all(dir.join("library.sqlite.part")).unwrap();
    let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
    assert!(matches!(
        lib.notice(),
        Some(StorageNotice::TakeoverFailed(_))
    ));
    assert_eq!(lib.len(), 4);
    assert!(!dir.join("library.sqlite").exists());
    // Changes still go to the old file.
    lib.set_mix_point(1, false, Some(42.0)).unwrap();
    drop(lib);
    let back = legacy::read_redb(&redb).unwrap();
    let t = back.data.tracks.iter().find(|t| t.id == 1).unwrap();
    assert_eq!(t.mix_in, Some(42.0));
}

fn synthetic(n: u64) -> Vec<Track> {
    (1..=n)
        .map(|i| {
            let mut t = Track {
                id: i,
                path: PathBuf::from(format!("/music/a{}/track {i}.mp3", i % 97)),
                title: format!("Track {i}"),
                artist: format!("Artist {}", i % 997),
                album: "Album".into(),
                genre: "House".into(),
                bpm: 100.0 + (i % 60) as f64,
                key: "8A".into(),
                duration: 300.0,
                added: 1_700_000_000 + i,
                mix_in: Some(16.0),
                mix_out: Some(260.0),
                ..Default::default()
            };
            t.hot_cues[0] = Some(HotCue {
                position: 1.0,
                color: HOT_CUE_COLORS[0],
                label: String::new(),
            });
            t
        })
        .collect()
}

#[test]
fn fifty_thousand_tracks_load_fast_and_single_writes_are_quick() {
    let dir = tmp("speed");
    let path = dir.join("library.sqlite");
    {
        let mut s = library::sqlite::SqliteStore::open(&path).unwrap();
        s.apply(&[WriteOp::PutTracks(synthetic(50_000))]).unwrap();
        // One change in its own transaction (as the writer does it). Judged
        // by the median and the 90th percentile: a single slow write (the OS
        // flushing the disk, a virus scanner, other tests running in
        // parallel) says nothing about the store and made this test flaky.
        let mut t = synthetic(1).remove(0);
        let mut times: Vec<std::time::Duration> = (0..100)
            .map(|k| {
                t.rating = (k % 5) as u8;
                let start = std::time::Instant::now();
                s.apply(&[WriteOp::PutTracks(vec![t.clone()])]).unwrap();
                start.elapsed()
            })
            .collect();
        times.sort();
        let (median, p90, worst) = (times[50], times[90], times[99]);
        eprintln!("single change of 100: median {median:?}, 90 % {p90:?}, worst {worst:?}");
        assert!(median.as_micros() < 2_000, "median single write {median:?}");
        assert!(
            p90.as_micros() < 5_000,
            "90 % of single writes under {p90:?}"
        );
    }
    let start = std::time::Instant::now();
    let lib = Library::open(&path).unwrap();
    let el = start.elapsed();
    eprintln!("load 50 000 tracks: {el:?}");
    assert_eq!(lib.len(), 50_000);
    assert!(el.as_millis() < 1000, "loading took {el:?}");
}

/// Takeover of a big library (measurement):
/// `cargo test --release -p library --test sqlite_takeover big -- --ignored --nocapture`
#[test]
#[ignore]
fn big_takeover_timing() {
    let dir = tmp("big");
    let redb = dir.join("library.redb");
    {
        let mut s = RedbStore::open(&redb).unwrap();
        s.apply(&[WriteOp::PutTracks(synthetic(50_000))]).unwrap();
        let hist: Vec<WriteOp> = (0..20_000)
            .map(|i| {
                WriteOp::AddHistory(HistoryEntry {
                    played_at_ms: 1_700_000_000_000 + i * 1000,
                    track: 1 + i % 50_000,
                })
            })
            .collect();
        s.apply(&hist).unwrap();
    }
    let start = std::time::Instant::now();
    let lib = Library::open(&redb).unwrap();
    eprintln!(
        "takeover of 50 000 tracks + 20 000 history entries: {:?} (report {:?})",
        start.elapsed(),
        lib.takeover_report()
    );
}
