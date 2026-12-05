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
    // Broken files must never take the import down (lofty is robust, but a
    // panic here would end the whole scan thread).
    let tagged = std::panic::catch_unwind(|| lofty::read_from_path(path)).unwrap_or_else(|_| {
        Err(lofty::error::LoftyError::new(
            lofty::error::ErrorKind::UnknownFormat,
        ))
    });
    t.file_format = path
        .extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_default();
    if let Ok(tagged) = tagged {
        t.duration = tagged.properties().duration().as_secs_f64();
        t.bitrate = tagged.properties().audio_bitrate().unwrap_or(0);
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
            t.year = tag.year().unwrap_or(0);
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

/// The cover picture stored in the tags (front cover, else the first
/// picture): raw image bytes (JPEG/PNG …).
pub fn read_cover(path: &Path) -> Option<Vec<u8>> {
    let tagged = std::panic::catch_unwind(|| lofty::read_from_path(path))
        .ok()?
        .ok()?;
    let mut best: Option<Vec<u8>> = None;
    for tag in tagged.tags() {
        for p in tag.pictures() {
            if p.pic_type() == lofty::picture::PictureType::CoverFront {
                return Some(p.data().to_vec());
            }
            if best.is_none() {
                best = Some(p.data().to_vec());
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal 16-bit stereo WAV without any tags.
    fn plain_wav(secs: u32) -> Vec<u8> {
        let sr = 8_000u32;
        let data = sr * secs * 4;
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&sr.to_le_bytes());
        v.extend_from_slice(&(sr * 4).to_le_bytes());
        v.extend_from_slice(&4u16.to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data.to_le_bytes());
        v.resize(v.len() + data as usize, 0);
        v
    }

    #[test]
    fn files_without_tags_empty_or_broken_still_import() {
        let dir = std::env::temp_dir().join(format!("cratedeck_scan_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("No Tags Here.wav");
        std::fs::write(&plain, plain_wav(3)).unwrap();
        let t = read_track(&plain);
        assert_eq!(t.title, "No Tags Here");
        assert!(t.artist.is_empty());
        assert!((t.duration - 3.0).abs() < 0.1, "{}", t.duration);
        let empty = dir.join("Empty.mp3");
        std::fs::write(&empty, b"").unwrap();
        let t = read_track(&empty);
        assert_eq!((t.title.as_str(), t.duration), ("Empty", 0.0));
        let junk = dir.join("Junk.flac");
        std::fs::write(&junk, b"fLaC this is not a real flac file at all").unwrap();
        assert_eq!(read_track(&junk).title, "Junk");
        let _ = std::fs::remove_dir_all(&dir);
    }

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
