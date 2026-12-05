//! Import of foreign DJ libraries: Rekordbox XML and Traktor NML.
//!
//! Both formats are parsed with a streaming XML reader. The result is a
//! neutral [`ExternalLibrary`] that [`crate::Library::merge_external`] folds
//! into the collection (matching tracks by file path).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

use crate::scan::normalize_key;

/// A track as described by a foreign library.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExternalTrack {
    /// Id inside the foreign library (used by its playlists).
    pub ext_id: String,
    /// File path.
    pub path: PathBuf,
    /// Title.
    pub title: String,
    /// Artist.
    pub artist: String,
    /// Album.
    pub album: String,
    /// Genre.
    pub genre: String,
    /// BPM.
    pub bpm: f64,
    /// Camelot key.
    pub key: String,
    /// Duration in seconds.
    pub duration: f64,
    /// First beat in seconds.
    pub grid_offset: Option<f64>,
    /// All tempo markers: (time s, BPM (0 = track tempo), bar position 1–4).
    pub tempo_points: Vec<(f64, f64, Option<u8>)>,
    /// Main cue in seconds.
    pub cue_point: Option<f64>,
    /// Hot cues (slot, seconds, colour).
    pub hot_cues: Vec<(usize, f64, Option<u32>)>,
}

/// Parsed foreign library.
#[derive(Debug, Clone, Default)]
pub struct ExternalLibrary {
    /// Tracks.
    pub tracks: Vec<ExternalTrack>,
    /// Playlists: name and the `ext_id`s of their tracks.
    pub playlists: Vec<(String, Vec<String>)>,
    /// For each playlist the folders it is in (outermost first; empty =
    /// top level).
    pub playlist_folders: Vec<Vec<String>>,
}

/// Errors while importing.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    /// File could not be read.
    #[error("Datei konnte nicht gelesen werden: {0}")]
    Io(#[from] std::io::Error),
    /// Malformed XML.
    #[error("Ungültiges XML: {0}")]
    Xml(String),
}

fn attrs(e: &BytesStart<'_>) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for a in e.attributes().flatten() {
        let k = a.key.as_ref().to_string();
        let v = a
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| a.value.to_string());
        m.insert(k, v);
    }
    m
}

fn num(m: &HashMap<String, String>, k: &str) -> Option<f64> {
    m.get(k)
        .and_then(|v| v.trim().replace(',', ".").parse().ok())
}

fn s(m: &HashMap<String, String>, k: &str) -> String {
    m.get(k).cloned().unwrap_or_default()
}

/// Convert a Rekordbox `file://localhost/...` URL to a path.
pub fn rekordbox_location_to_path(loc: &str) -> PathBuf {
    let rest = loc
        .strip_prefix("file://localhost")
        .or_else(|| loc.strip_prefix("file://"))
        .unwrap_or(loc);
    let decoded = percent_encoding::percent_decode_str(rest)
        .decode_utf8_lossy()
        .to_string();
    // "/C:/Music/x.mp3" → "C:/Music/x.mp3" on Windows-style paths.
    let b = decoded.as_bytes();
    if b.len() > 3 && b[0] == b'/' && b[2] == b':' {
        PathBuf::from(&decoded[1..])
    } else {
        PathBuf::from(decoded)
    }
}

/// Parse a Rekordbox XML export.
pub fn parse_rekordbox_xml(text: &str) -> Result<ExternalLibrary, ImportError> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);
    let mut lib = ExternalLibrary::default();
    let mut in_collection = false;
    let mut current: Option<ExternalTrack> = None;
    let mut playlist_stack: Vec<Option<(String, Vec<String>)>> = Vec::new();
    // Names of the folder nodes we are in (None for playlist nodes).
    let mut folder_stack: Vec<Option<String>> = Vec::new();
    let folder_path = |st: &[Option<String>]| -> Vec<String> {
        st.iter()
            .flatten()
            .filter(|n| n.as_str() != "ROOT")
            .cloned()
            .collect()
    };
    loop {
        let ev = reader
            .read_event()
            .map_err(|e| ImportError::Xml(e.to_string()))?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                let name = e.name();
                let name = name.as_ref();
                let a = attrs(e);
                match name {
                    "COLLECTION" => in_collection = !empty,
                    "TRACK" if in_collection => {
                        let t = ExternalTrack {
                            ext_id: s(&a, "TrackID"),
                            path: rekordbox_location_to_path(&s(&a, "Location")),
                            title: s(&a, "Name"),
                            artist: s(&a, "Artist"),
                            album: s(&a, "Album"),
                            genre: s(&a, "Genre"),
                            bpm: num(&a, "AverageBpm").unwrap_or(0.0),
                            key: normalize_key(&s(&a, "Tonality")),
                            duration: num(&a, "TotalTime").unwrap_or(0.0),
                            ..Default::default()
                        };
                        if empty {
                            lib.tracks.push(t);
                        } else {
                            current = Some(t);
                        }
                    }
                    "TEMPO" => {
                        if let Some(t) = current.as_mut() {
                            if let (Some(at), Some(b)) = (num(&a, "Inizio"), num(&a, "Bpm")) {
                                let bar = num(&a, "Battito").map(|x| x.clamp(1.0, 4.0) as u8);
                                t.tempo_points.push((at, b, bar));
                            }
                            if t.grid_offset.is_none() {
                                t.grid_offset = num(&a, "Inizio");
                                if t.bpm <= 0.0 {
                                    t.bpm = num(&a, "Bpm").unwrap_or(0.0);
                                }
                            }
                        }
                    }
                    "POSITION_MARK" => {
                        if let Some(t) = current.as_mut() {
                            let start = num(&a, "Start").unwrap_or(0.0);
                            let n = num(&a, "Num").unwrap_or(-1.0) as i32;
                            let color = match (num(&a, "Red"), num(&a, "Green"), num(&a, "Blue")) {
                                (Some(r), Some(g), Some(b)) => {
                                    Some(((r as u32) << 16) | ((g as u32) << 8) | b as u32)
                                }
                                _ => None,
                            };
                            if n >= 0 {
                                t.hot_cues.push((n as usize, start, color));
                            } else if t.cue_point.is_none() {
                                t.cue_point = Some(start);
                            }
                        }
                    }
                    "NODE" => {
                        // Type="1" = playlist, Type="0" = folder.
                        let entry = if s(&a, "Type") == "1" {
                            Some((s(&a, "Name"), Vec::new()))
                        } else {
                            None
                        };
                        if empty {
                            if let Some(p) = entry {
                                lib.playlists.push(p);
                                lib.playlist_folders.push(folder_path(&folder_stack));
                            }
                        } else {
                            folder_stack.push(entry.is_none().then(|| s(&a, "Name")));
                            playlist_stack.push(entry);
                        }
                    }
                    "TRACK" => {
                        if let Some(Some((_, ids))) = playlist_stack.last_mut() {
                            ids.push(s(&a, "Key"));
                        }
                    }
                    _ => {}
                }
            }
            Event::End(e) => match e.name().as_ref() {
                "TRACK" => {
                    if let Some(t) = current.take() {
                        lib.tracks.push(t);
                    }
                }
                "COLLECTION" => in_collection = false,
                "NODE" => {
                    folder_stack.pop();
                    if let Some(Some(p)) = playlist_stack.pop() {
                        lib.playlists.push(p);
                        lib.playlist_folders.push(folder_path(&folder_stack));
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(lib)
}

/// Build a path from Traktor's `VOLUME` + `DIR` (`/:Users/:me/:`) + `FILE`.
pub fn traktor_location_to_path(volume: &str, dir: &str, file: &str) -> PathBuf {
    let dir = dir.replace("/:", "/");
    let joined = format!("{dir}{file}");
    if volume.ends_with(':') {
        // Windows drive letter.
        return PathBuf::from(format!("{volume}{joined}"));
    }
    let direct = PathBuf::from(&joined);
    if direct.exists() || volume.is_empty() {
        return direct;
    }
    let mounted = PathBuf::from(format!("/Volumes/{volume}{joined}"));
    if mounted.exists() {
        mounted
    } else {
        direct
    }
}

fn traktor_key_to_path(key: &str) -> PathBuf {
    // PRIMARYKEY KEY="C:/:Music/:file.mp3" or "Macintosh HD/:Users/:x/:f.mp3"
    let (vol, rest) = match key.find("/:") {
        Some(i) => (&key[..i], &key[i..]),
        None => ("", key),
    };
    let (dir, file) = match rest.rfind("/:") {
        Some(i) => (&rest[..i + 2], &rest[i + 2..]),
        None => ("", rest),
    };
    traktor_location_to_path(vol, dir, file)
}

/// Parse a Traktor `collection.nml`.
pub fn parse_traktor_nml(text: &str) -> Result<ExternalLibrary, ImportError> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);
    let mut lib = ExternalLibrary::default();
    let mut current: Option<ExternalTrack> = None;
    let mut playlist: Option<(String, Vec<String>)> = None;
    let mut node_names: Vec<String> = Vec::new();
    loop {
        let ev = reader
            .read_event()
            .map_err(|e| ImportError::Xml(e.to_string()))?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                let a = attrs(e);
                match e.name().as_ref() {
                    "ENTRY" if playlist.is_none() => {
                        let t = ExternalTrack {
                            title: s(&a, "TITLE"),
                            artist: s(&a, "ARTIST"),
                            ..Default::default()
                        };
                        if empty {
                            lib.tracks.push(t);
                        } else {
                            current = Some(t);
                        }
                    }
                    "LOCATION" => {
                        if let Some(t) = current.as_mut() {
                            t.path = traktor_location_to_path(
                                &s(&a, "VOLUME"),
                                &s(&a, "DIR"),
                                &s(&a, "FILE"),
                            );
                            t.ext_id = t.path.to_string_lossy().to_string();
                        }
                    }
                    "ALBUM" => {
                        if let Some(t) = current.as_mut() {
                            t.album = s(&a, "TITLE");
                        }
                    }
                    "INFO" => {
                        if let Some(t) = current.as_mut() {
                            t.genre = s(&a, "GENRE");
                            t.duration = num(&a, "PLAYTIME_FLOAT")
                                .or_else(|| num(&a, "PLAYTIME"))
                                .unwrap_or(0.0);
                            if t.key.is_empty() {
                                t.key = normalize_key(&s(&a, "KEY"));
                            }
                        }
                    }
                    "TEMPO" => {
                        if let Some(t) = current.as_mut() {
                            t.bpm = num(&a, "BPM").unwrap_or(0.0);
                        }
                    }
                    "GRID" => {
                        // Traktor: <CUE_V2 TYPE="4"><GRID BPM="…"/></CUE_V2>
                        if let (Some(t), Some(b)) = (current.as_mut(), num(&a, "BPM")) {
                            if let Some(p) = t.tempo_points.last_mut() {
                                p.1 = b;
                            }
                        }
                    }
                    "MUSICAL_KEY" => {
                        if let Some(t) = current.as_mut() {
                            if let Some(v) = num(&a, "VALUE") {
                                let v = v as u8;
                                let k = analysis::MusicalKey::new(v % 12, v >= 12);
                                t.key = k.camelot_string();
                            }
                        }
                    }
                    "CUE_V2" => {
                        if let Some(t) = current.as_mut() {
                            let start = num(&a, "START").unwrap_or(0.0) / 1000.0;
                            let ty = num(&a, "TYPE").unwrap_or(0.0) as i32;
                            let hc = num(&a, "HOTCUE").unwrap_or(-1.0) as i32;
                            if ty == 4 {
                                // Grid marker (its tempo may follow in a GRID element).
                                t.tempo_points.push((start, 0.0, None));
                                if t.grid_offset.is_none() {
                                    t.grid_offset = Some(start);
                                }
                            } else if hc >= 0 {
                                t.hot_cues.push((hc as usize, start, None));
                            } else if ty == 0 && t.cue_point.is_none() {
                                t.cue_point = Some(start);
                            }
                        }
                    }
                    "NODE" => {
                        let name = s(&a, "NAME");
                        if s(&a, "TYPE") == "PLAYLIST" && !empty {
                            playlist = Some((name.clone(), Vec::new()));
                        }
                        if !empty {
                            node_names.push(name);
                        }
                    }
                    "PRIMARYKEY" => {
                        if let Some((_, ids)) = playlist.as_mut() {
                            ids.push(
                                traktor_key_to_path(&s(&a, "KEY"))
                                    .to_string_lossy()
                                    .to_string(),
                            );
                        }
                    }
                    _ => {}
                }
            }
            Event::End(e) => match e.name().as_ref() {
                "ENTRY" => {
                    if let Some(t) = current.take() {
                        lib.tracks.push(t);
                    }
                }
                "NODE" => {
                    node_names.pop();
                    if let Some(p) = playlist.take() {
                        lib.playlists.push(p);
                        lib.playlist_folders.push(
                            node_names
                                .iter()
                                .filter(|n| !n.starts_with('$'))
                                .cloned()
                                .collect(),
                        );
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    // Traktor's built-in "$ROOT" etc. are folders, not playlists – nothing to filter.
    Ok(lib)
}

/// Parse a file, choosing the format by extension (`.xml` / `.nml`).
pub fn parse_file(path: &Path) -> Result<ExternalLibrary, ImportError> {
    let text = std::fs::read_to_string(path)?;
    let is_nml = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("nml"))
        || text.contains("<NML");
    if is_nml {
        parse_traktor_nml(&text)
    } else {
        parse_rekordbox_xml(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RB: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<DJ_PLAYLISTS Version="1.0.0">
  <COLLECTION Entries="2">
    <TRACK TrackID="1" Name="Night Drive" Artist="Test Artist" Genre="House" TotalTime="300" AverageBpm="124.00" Tonality="Am" Location="file://localhost/C:/Music/Night%20Drive.mp3">
      <TEMPO Inizio="0.120" Bpm="124.00" Metro="4/4" Battito="1"/>
      <POSITION_MARK Name="" Type="0" Start="0.120" Num="-1"/>
      <POSITION_MARK Name="Drop" Type="0" Start="60.5" Num="0" Red="40" Green="226" Blue="20"/>
    </TRACK>
    <TRACK TrackID="2" Name="Second" Artist="B" AverageBpm="128" Tonality="8B" Location="file://localhost/Users/me/Music/second.flac"/>
  </COLLECTION>
  <PLAYLISTS>
    <NODE Type="0" Name="ROOT" Count="1">
      <NODE Name="Warmup" Type="1" KeyType="0" Entries="2">
        <TRACK Key="2"/>
        <TRACK Key="1"/>
      </NODE>
    </NODE>
  </PLAYLISTS>
</DJ_PLAYLISTS>"#;

    #[test]
    fn parses_rekordbox() {
        let lib = parse_rekordbox_xml(RB).unwrap();
        assert_eq!(lib.tracks.len(), 2);
        let t = &lib.tracks[0];
        assert_eq!(t.title, "Night Drive");
        assert_eq!(t.path, PathBuf::from("C:/Music/Night Drive.mp3"));
        assert_eq!(t.key, "8A");
        assert_eq!(t.bpm, 124.0);
        assert_eq!(t.grid_offset, Some(0.12));
        assert_eq!(t.cue_point, Some(0.12));
        assert_eq!(t.hot_cues, vec![(0, 60.5, Some(0x28E214))]);
        assert_eq!(
            lib.tracks[1].path,
            PathBuf::from("/Users/me/Music/second.flac")
        );
        assert_eq!(
            lib.playlists,
            vec![("Warmup".to_string(), vec!["2".into(), "1".into()])]
        );
    }

    /// rekordbox: a live track with three tempo sections.
    const RB_VAR: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<DJ_PLAYLISTS Version="1.0.0"><COLLECTION Entries="1">
<TRACK TrackID="9" Name="Live" Artist="Band" AverageBpm="121.00" Location="file://localhost/C:/Music/live.mp3">
  <TEMPO Inizio="0.250" Bpm="120.00" Metro="4/4" Battito="1"/>
  <TEMPO Inizio="32.252" Bpm="122.00" Metro="4/4" Battito="1"/>
  <TEMPO Inizio="64.711" Bpm="119.50" Metro="4/4" Battito="3"/>
</TRACK></COLLECTION></DJ_PLAYLISTS>"#;

    #[test]
    fn rekordbox_takes_every_tempo_marker() {
        let lib = parse_rekordbox_xml(RB_VAR).unwrap();
        let t = &lib.tracks[0];
        assert_eq!(t.tempo_points.len(), 3);
        assert_eq!(t.grid_offset, Some(0.25));
        let pts: Vec<(f64, f64, Option<u8>)> = t.tempo_points.clone();
        let g = analysis::grid::BeatGrid::from_tempo_points(&pts);
        assert_eq!(g.markers.len(), 3);
        // 32 s at 120 BPM = 64 beats; the third point is on beat 3 of a bar.
        assert_eq!(g.markers[1].beat - g.markers[0].beat, 64);
        assert_eq!(g.markers[2].beat.rem_euclid(4), 2);
        assert!((g.bpm_at(40.0) - 122.0).abs() < 0.3);
        assert!((g.bpm_at(90.0) - 119.5).abs() < 1e-9);
    }

    /// Traktor: two grid markers, the second with its own tempo.
    const NML_VAR: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="19"><COLLECTION ENTRIES="1">
<ENTRY TITLE="Funk" ARTIST="Band">
<LOCATION DIR="/:Music/:" FILE="funk.mp3" VOLUME="D:" VOLUMEID="x"></LOCATION>
<TEMPO BPM="100.000000" BPM_QUALITY="100.000000"></TEMPO>
<CUE_V2 NAME="Beat Marker" DISPL_ORDER="0" TYPE="4" START="500" LEN="0" REPEATS="-1" HOTCUE="-1"><GRID BPM="100.000000"></GRID></CUE_V2>
<CUE_V2 NAME="Beat Marker" DISPL_ORDER="0" TYPE="4" START="48500" LEN="0" REPEATS="-1" HOTCUE="-1"><GRID BPM="104.000000"></GRID></CUE_V2>
</ENTRY></COLLECTION></NML>"#;

    #[test]
    fn traktor_takes_every_grid_marker() {
        let lib = parse_traktor_nml(NML_VAR).unwrap();
        let t = &lib.tracks[0];
        assert_eq!(
            t.tempo_points,
            vec![(0.5, 100.0, None), (48.5, 104.0, None)]
        );
        assert_eq!(t.grid_offset, Some(0.5));
        let g = analysis::grid::BeatGrid::from_tempo_points(&t.tempo_points);
        assert_eq!(g.markers[1].beat - g.markers[0].beat, 80);
        assert!((g.bpm_at(60.0) - 104.0).abs() < 1e-9);
    }

    const NML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="19"><COLLECTION ENTRIES="1">
<ENTRY TITLE="Deep Tune" ARTIST="Someone">
<LOCATION DIR="/:Music/:Deep/:" FILE="deep.mp3" VOLUME="D:" VOLUMEID="x"></LOCATION>
<ALBUM TITLE="LP"></ALBUM>
<INFO GENRE="Techno" PLAYTIME="400" PLAYTIME_FLOAT="399.5"></INFO>
<TEMPO BPM="130.000000" BPM_QUALITY="100.000000"></TEMPO>
<MUSICAL_KEY VALUE="21"></MUSICAL_KEY>
<CUE_V2 NAME="AutoGrid" DISPL_ORDER="0" TYPE="4" START="52.5" LEN="0" REPEATS="-1" HOTCUE="0"></CUE_V2>
<CUE_V2 NAME="n.n." DISPL_ORDER="0" TYPE="0" START="30000" LEN="0" REPEATS="-1" HOTCUE="1"></CUE_V2>
</ENTRY></COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="1">
<NODE TYPE="PLAYLIST" NAME="Peak"><PLAYLIST ENTRIES="1" TYPE="LIST">
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="D:/:Music/:Deep/:deep.mp3"></PRIMARYKEY></ENTRY>
</PLAYLIST></NODE></SUBNODES></NODE></PLAYLISTS></NML>"#;

    #[test]
    fn parses_traktor() {
        let lib = parse_traktor_nml(NML).unwrap();
        assert_eq!(lib.tracks.len(), 1);
        let t = &lib.tracks[0];
        assert_eq!(t.title, "Deep Tune");
        assert_eq!(t.album, "LP");
        assert_eq!(t.path, PathBuf::from("D:/Music/Deep/deep.mp3"));
        assert_eq!(t.bpm, 130.0);
        assert_eq!(t.key, "8A"); // 21 = Am
        assert_eq!(t.grid_offset, Some(0.0525));
        assert_eq!(t.hot_cues, vec![(1, 30.0, None)]);
        assert!((t.duration - 399.5).abs() < 1e-9);
        assert_eq!(lib.playlists.len(), 1);
        assert_eq!(lib.playlists[0].0, "Peak");
        assert_eq!(lib.playlists[0].1, vec![t.ext_id.clone()]);
    }
}
