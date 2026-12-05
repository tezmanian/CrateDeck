//! Disk cache for separated stems.
//!
//! Stems can be computed ahead of time (for selected tracks, a playlist or
//! the whole collection) or are saved after a live separation. On load the
//! cache is used if it is up to date; otherwise the deck separates live.
//!
//! Layout: `<data>/Stems/<track id>/{vocals,drums,bass}.flac` (16-bit
//! stereo, lossless) plus `meta.json` (source file size, sample rate,
//! separator). The fourth stem (melody) is never stored – it is the
//! residual of the original.

use crate::i18n::tr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use analysis::stems::StemSet;
use flacenc::component::BitRepr;
use flacenc::error::Verify;
use library::Track;
use serde::{Deserialize, Serialize};

use crate::config;

const NAMES: [&str; 3] = ["vocals", "drums", "bass"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Meta {
    file_size: u64,
    sample_rate: u32,
    separator: String,
}

/// Root folder of the cache.
pub fn root() -> PathBuf {
    config::data_dir().join("Stems")
}

fn dir(track: &Track) -> PathBuf {
    root().join(track.id.to_string())
}

/// The cached vocal stem of a track (FLAC).
pub fn vocals_path(track: &Track) -> PathBuf {
    dir(track).join("vocals.flac")
}

fn read_meta(track: &Track) -> Option<Meta> {
    let text = std::fs::read_to_string(dir(track).join("meta.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// Are up-to-date stems cached for this track?
pub fn is_cached(track: &Track) -> bool {
    read_meta(track).is_some_and(|m| m.file_size == track.file_size || track.file_size == 0)
        && NAMES
            .iter()
            .all(|n| dir(track).join(format!("{n}.flac")).is_file())
}

/// Name of the separator that produced the cached stems.
pub fn cached_separator(track: &Track) -> Option<String> {
    read_meta(track).map(|m| m.separator)
}

pub(crate) fn write_flac(path: &Path, samples: &[i16], sample_rate: u32) -> Result<(), String> {
    let data: Vec<i32> = samples.iter().map(|&s| s as i32).collect();
    let src = flacenc::source::MemSource::from_samples(&data, 2, 16, sample_rate as usize);
    let cfg = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|e| format!("{:?}", e.1))?;
    let stream =
        flacenc::encode_with_fixed_block_size(&cfg, src, 4096).map_err(|e| format!("{e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream
        .write(&mut sink)
        .map_err(|_| tr("FLAC konnte nicht geschrieben werden").to_string())?;
    std::fs::write(path, sink.as_slice()).map_err(|e| e.to_string())
}

/// Store stems (computed at `sample_rate`) for a track.
pub fn save(
    track: &Track,
    vocals: &[i16],
    drums: &[i16],
    bass: &[i16],
    sample_rate: u32,
    separator: &str,
) -> Result<(), String> {
    let d = dir(track);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    for (name, buf) in NAMES.iter().zip([vocals, drums, bass]) {
        write_flac(&d.join(format!("{name}.flac")), buf, sample_rate)?;
    }
    let meta = Meta {
        file_size: track.file_size,
        sample_rate,
        separator: separator.to_string(),
    };
    std::fs::write(
        d.join("meta.json"),
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())
}

/// Load cached stems, converted to `engine_rate`. `frames` is the length
/// of the decoded track so the stems line up exactly.
pub fn load(track: &Track, engine_rate: u32, frames: usize) -> Option<StemSet> {
    if !is_cached(track) {
        return None;
    }
    let d = dir(track);
    let never = AtomicBool::new(false);
    let mut out: Vec<Vec<i16>> = Vec::with_capacity(3);
    for n in NAMES {
        let (samples, sr) =
            core_audio::track::decode_native(&d.join(format!("{n}.flac")), Some(&never)).ok()?;
        let samples = core_audio::track::resample_stereo(&samples, sr, engine_rate);
        let mut v: Vec<i16> = samples
            .iter()
            .map(|x| (x.clamp(-1.0, 1.0) * 32_767.0).round() as i16)
            .collect();
        v.resize(frames * 2, 0);
        out.push(v);
    }
    let bass = out.pop()?;
    let drums = out.pop()?;
    let vocals = out.pop()?;
    Some(StemSet {
        vocals,
        drums,
        bass,
    })
}

/// Delete the cached stems of a track.
pub fn remove(track: &Track) {
    let _ = std::fs::remove_dir_all(dir(track));
}

/// Total size of the cache in bytes.
pub fn size_bytes() -> u64 {
    walk_size(&root())
}

fn walk_size(p: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(p) else {
        return 0;
    };
    rd.flatten()
        .map(|e| {
            let p = e.path();
            if p.is_dir() {
                walk_size(&p)
            } else {
                e.metadata().map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load_roundtrip() {
        let dir = std::env::temp_dir().join("cratedeck_stem_cache_test");
        std::fs::create_dir_all(&dir).unwrap();
        let audio = dir.join("t.wav");
        std::fs::write(&audio, vec![0u8; 1234]).unwrap();
        let track = Track {
            id: u64::MAX - std::process::id() as u64,
            path: audio,
            file_size: 1234,
            ..Default::default()
        };
        let n = 44_100;
        let v: Vec<i16> = (0..n * 2)
            .map(|i| ((i as f32 * 0.01).sin() * 8000.0) as i16)
            .collect();
        let d: Vec<i16> = v.iter().map(|x| x / 2).collect();
        let b: Vec<i16> = v.iter().map(|x| -x).collect();
        assert!(!is_cached(&track));
        save(&track, &v, &d, &b, 44_100, "Test").unwrap();
        assert!(is_cached(&track));
        assert_eq!(cached_separator(&track).as_deref(), Some("Test"));
        let set = load(&track, 44_100, n).unwrap();
        assert_eq!(set.vocals.len(), n * 2);
        // Lossless (FLAC 16 bit) – allow ±1 LSB from float conversion.
        assert!(set.vocals.iter().zip(&v).all(|(a, b)| (a - b).abs() <= 1));
        assert!(set.bass.iter().zip(&b).all(|(a, b)| (a - b).abs() <= 1));
        // A changed source file invalidates the cache.
        let changed = Track {
            file_size: 999,
            ..track.clone()
        };
        assert!(!is_cached(&changed));
        remove(&track);
        assert!(!is_cached(&track));
    }
}
