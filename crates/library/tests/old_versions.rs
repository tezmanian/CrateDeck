//! Libraries written by CrateDeck 0.3.0 and 0.4.0 open without loss.
//!
//! The databases in `tests/fixtures/v*/library.redb` were written by the
//! real code of those versions (generator: a test run in a checkout of the
//! release commit). They are copied before opening, so the fixtures stay
//! untouched.

use std::path::{Path, PathBuf};

use library::{GridSource, Library, ListKind, SortColumn, Source};

fn fixture(version: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(version)
        .join("library.redb")
}

fn check(version: &str) {
    let src = fixture(version);
    assert!(src.exists(), "missing fixture {}", src.display());
    let dir = std::env::temp_dir().join(format!("cratedeck_old_{version}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("library.redb");
    std::fs::copy(&src, &db).unwrap();

    let mut lib = Library::open(&db).expect("old library opens");
    assert_eq!(lib.len(), 3, "{version}: all tracks");
    let ids = lib.query(Source::Collection, "", SortColumn::Title, true);
    let by_title = |lib: &Library, t: &str| {
        lib.tracks()
            .iter()
            .find(|x| x.title == t)
            .cloned()
            .unwrap_or_else(|| panic!("{version}: track {t}"))
    };
    let one = by_title(&lib, "One");
    assert_eq!(
        (one.bpm, one.grid_offset, one.key.as_str()),
        (124.0, 0.12, "8A")
    );
    assert_eq!(one.cue_point, 1.5);
    assert_eq!(one.hot_cues[0].as_ref().map(|h| h.position), Some(10.0));
    assert_eq!(one.hot_cues[2].as_ref().map(|h| h.position), Some(32.25));
    assert!(one.hot_cues[1].is_none());
    assert_eq!(one.comment, "äöü – Ünïcödé");
    assert_eq!(one.play_count, 1);
    let two = by_title(&lib, "Two");
    assert_eq!((two.bpm, two.grid_offset), (127.5, 0.3));
    assert_eq!(two.grid_source, GridSource::Manual);
    assert!(two.grid_locked);
    assert_eq!(two.auto_grid, Some((126.0, 0.2)));
    assert_eq!(two.key, "9B");
    let three = by_title(&lib, "Drei");
    assert_eq!(three.loudness, Some(-9.5));
    assert_eq!(three.rating, 4);
    assert!(three.stems_cached);
    assert_eq!(three.stems_source, "CrateDeck DSP");
    // Fields newer than the fixture have their defaults.
    assert!(one.grid.is_empty() && one.auto_markers.is_empty() && !one.tempo_variable());
    let g = one.beat_grid();
    assert!(!g.is_variable());
    assert!(
        (g.beat_at(0.12) - g.beat_at(0.12).round()).abs() < 1e-9,
        "beat on the old offset"
    );
    assert!((g.bpm_at(100.0) - 124.0).abs() < 1e-12);
    assert!(one.audible.is_none() && !one.mix_in_manual && !one.mix_out_manual);
    // Lists, history, folders, settings.
    let lists = lib.lists();
    assert_eq!(lists.len(), 2);
    let warm = lists.iter().find(|l| l.name == "Warm-up").unwrap();
    assert_eq!(warm.kind, ListKind::Playlist);
    assert_eq!(warm.tracks, vec![three.id, one.id], "order kept");
    let peak = lists.iter().find(|l| l.name == "Peak Time").unwrap();
    assert_eq!(
        (peak.kind, peak.tracks.clone()),
        (ListKind::Crate, vec![two.id])
    );
    assert_eq!(lib.history().len(), 2);
    assert_eq!(lib.folders, vec![PathBuf::from("C:/Music")]);
    assert_eq!(
        lib.setting::<String>("fixture_note").as_deref(),
        Some("written by an old version")
    );
    assert_eq!(ids.len(), 3);
    // Still writable with the current version, and the change persists.
    lib.set_mix_point(one.id, false, Some(20.0)).unwrap();
    drop(lib);
    let lib = Library::open(&db).unwrap();
    assert_eq!(lib.get(one.id).unwrap().mix_in, Some(20.0));
    assert_eq!(lib.len(), 3);
    drop(lib);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn library_from_0_3_0_loads_without_loss() {
    check("v0.3.0");
}

#[test]
fn library_from_0_4_0_loads_without_loss() {
    check("v0.4.0");
}
