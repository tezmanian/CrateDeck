//! Folder scanning and tag reading (lofty).
//!
//! Scanning is pure I/O and runs on a background thread; it produces
//! [`Track`] values without ids that the library then stores in one batch.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use lofty::prelude::*;

use crate::model::{now_secs, Track};

/// File extensions CrateDeck can play.
pub const AUDIO_EXTENSIONS: [&str; 10] = [
    "mp3", "flac", "wav", "wave", "aif", "aiff", "m4a", "aac", "ogg", "mp4",
];

/// Is this a supported audio file (by extension)?
pub fn is_audio_file(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

/// List all audio files below a folder (recursively).
pub fn find_audio_files(root: &Path, cancel: Option<&AtomicBool>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .flatten()
    {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            break;
        }
        if entry.file_type().is_file() && is_audio_file(entry.path()) {
            out.push(entry.into_path());
        }
    }
    out
}

fn parse_bpm(s: &str) -> f64 {
    s.trim().replace(',', ".").parse::<f64>().unwrap_or(0.0)
}

/// Normalise a key tag to Camelot notation (`"8A"`), if possible.
pub fn normalize_key(s: &str) -> String {
    analysis::MusicalKey::parse(s)
        .map(|k| k.camelot_string())
        .unwrap_or_default()
}

/// Read tags and properties of one file. Never fails: unreadable tags fall
/// back to the file name.
pub fn read_track(path: &Path) -> Track {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut t = Track {
        path: path.to_path_buf(),
        title: stem.clone(),
        added: now_secs(),
        file_size: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        ..Default::default()
    };
    if let Ok(tagged) = lofty::read_from_path(path) {
        t.duration = tagged.properties().duration().as_secs_f64();
        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            if let Some(v) = tag.title() {
                if !v.trim().is_empty() {
                    t.title = v.trim().to_string();
                }
            }
            t.artist = tag
                .artist()
                .map(|v| v.trim().to_string())
                .unwrap_or_default();
            t.album = tag
                .album()
                .map(|v| v.trim().to_string())
                .unwrap_or_default();
            t.genre = tag
                .genre()
                .map(|v| v.trim().to_string())
                .unwrap_or_default();
            t.comment = tag
                .comment()
                .map(|v| v.trim().to_string())
                .unwrap_or_default();
            if let Some(b) = tag
                .get_string(&ItemKey::Bpm)
                .or_else(|| tag.get_string(&ItemKey::IntegerBpm))
            {
                t.bpm = parse_bpm(b);
            }
            if let Some(k) = tag.get_string(&ItemKey::InitialKey) {
                t.key = normalize_key(k);
            }
        }
    }
    // "Artist - Title" file names without tags.
    if t.artist.is_empty() && t.title == stem {
        if let Some((a, b)) = stem.split_once(" - ") {
            t.artist = a.trim().to_string();
            t.title = b.trim().to_string();
        }
    }
    t.update_search_text();
    t
}

/// Scan a list of files, calling `progress(done, total)` regularly.
pub fn read_tracks(
    files: &[PathBuf],
    cancel: Option<&AtomicBool>,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Vec<Track> {
    let done = AtomicUsize::new(0);
    let mut out = Vec::with_capacity(files.len());
    for f in files {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            break;
        }
        out.push(read_track(f));
        let d = done.fetch_add(1, Ordering::Relaxed) + 1;
        if d.is_multiple_of(25) || d == files.len() {
            progress(d, files.len());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_audio_extensions() {
        assert!(is_audio_file(Path::new("a/b/song.MP3")));
        assert!(is_audio_file(Path::new("x.flac")));
        assert!(!is_audio_file(Path::new("cover.jpg")));
        assert!(!is_audio_file(Path::new("noext")));
    }

    #[test]
    fn key_normalisation() {
        assert_eq!(normalize_key("Am"), "8A");
        assert_eq!(normalize_key("8a"), "8A");
        assert_eq!(normalize_key("F#m"), "11A");
        assert_eq!(normalize_key("???"), "");
    }

    #[test]
    fn untagged_file_uses_filename() {
        let dir = std::env::temp_dir().join("cratedeck_scan_test");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("Some Artist - Great Tune.wav");
        std::fs::write(&p, b"not really audio").unwrap();
        let t = read_track(&p);
        assert_eq!(t.artist, "Some Artist");
        assert_eq!(t.title, "Great Tune");
        assert!(t.search_text.contains("great tune"));
    }
}
