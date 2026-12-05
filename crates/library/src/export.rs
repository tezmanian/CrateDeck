//! Open export of the library: JSON with everything (format described in
//! `docs/export-format.md`) and CSV with the track columns.
//!
//! Paths are written absolute and, for tracks inside one of the imported
//! music folders, also relative to that folder – so another program (or
//! CrateDeck on another computer) can find the files after a move.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    HistoryEntry, Library, ListFolder, ListKind, Result, SmartList, Track, TrackId, TrackList,
    VolumeRecord,
};

/// Name in the `format` field.
pub const FORMAT: &str = "cratedeck-library";
/// Version of the JSON format.
pub const VERSION: u32 = 3;

/// What to export (`None` = everything).
#[derive(Debug, Clone, Default)]
pub struct Scope {
    /// Only these tracks (e.g. a search result).
    pub tracks: Option<Vec<TrackId>>,
    /// Only these playlists/crates.
    pub lists: Option<Vec<u64>>,
}

impl Scope {
    /// One playlist or crate with its tracks.
    pub fn list(lib: &Library, id: u64) -> Self {
        Self {
            tracks: Some(lib.list(id).map(|l| l.tracks.clone()).unwrap_or_default()),
            lists: Some(vec![id]),
        }
    }

    /// Some tracks, no lists.
    pub fn tracks(ids: Vec<TrackId>) -> Self {
        Self {
            tracks: Some(ids),
            lists: Some(Vec::new()),
        }
    }
}

/// A path relative to a music folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelativePath {
    /// The music folder (absolute).
    pub folder: PathBuf,
    /// Path inside it, with `/` as separator.
    pub path: String,
}

/// A track of the export: every field of the library plus the relative path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportTrack {
    /// All fields.
    #[serde(flatten)]
    pub track: Track,
    /// Path relative to a music folder (if inside one).
    pub relative: Option<RelativePath>,
}

/// A playlist or crate of the export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportList {
    /// Id (as in the library).
    pub id: u64,
    /// Name.
    pub name: String,
    /// `"playlist"` (order and repeats matter) or `"crate"`.
    pub kind: String,
    /// Track ids in order.
    pub tracks: Vec<TrackId>,
    /// Playlist folder it is in (version 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<u64>,
    /// Music folder a mirrored crate stays connected to (version 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked: Option<PathBuf>,
}

/// The whole export file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportFile {
    /// Always [`FORMAT`].
    pub format: String,
    /// Format version ([`VERSION`]).
    pub version: u32,
    /// CrateDeck version that wrote it.
    pub app_version: String,
    /// When (unix seconds).
    pub exported_at: u64,
    /// The imported music folders.
    pub music_folders: Vec<PathBuf>,
    /// Tracks.
    pub tracks: Vec<ExportTrack>,
    /// Playlists and crates.
    pub lists: Vec<ExportList>,
    /// Play history of the exported tracks, oldest first.
    pub history: Vec<HistoryEntry>,
    /// Playlist folders (version 2).
    #[serde(default)]
    pub list_folders: Vec<ListFolder>,
    /// Smart playlists (version 2).
    #[serde(default)]
    pub smart_lists: Vec<SmartList>,
    /// Manual session starts of the history, unix ms (version 2).
    #[serde(default)]
    pub history_breaks: Vec<u64>,
    /// Drives of the music folders (version 2).
    #[serde(default)]
    pub volumes: Vec<VolumeRecord>,
    /// Music folders shown in the folder view (version 2; absent = all).
    #[serde(default)]
    pub folder_view: Option<Vec<PathBuf>>,
}

/// Relative path of `p` inside the longest matching folder.
pub fn relative_to(p: &Path, folders: &[PathBuf]) -> Option<RelativePath> {
    folders
        .iter()
        .filter_map(|f| p.strip_prefix(f).ok().map(|r| (f, r)))
        .max_by_key(|(f, _)| f.as_os_str().len())
        .map(|(f, r)| RelativePath {
            folder: f.clone(),
            path: r
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
        })
}

fn selected<'a>(lib: &'a Library, scope: &Scope) -> Vec<&'a Track> {
    match &scope.tracks {
        None => lib.tracks().iter().collect(),
        Some(ids) => {
            let mut seen = HashSet::new();
            ids.iter()
                .filter(|id| seen.insert(**id))
                .filter_map(|id| lib.get(*id))
                .collect()
        }
    }
}

/// Build the export.
pub fn build(lib: &Library, scope: &Scope) -> ExportFile {
    let tracks = selected(lib, scope);
    let ids: HashSet<TrackId> = tracks.iter().map(|t| t.id).collect();
    let lists = lib
        .lists()
        .iter()
        .filter(|l| scope.lists.as_ref().is_none_or(|w| w.contains(&l.id)))
        .map(|l| ExportList {
            id: l.id,
            name: l.name.clone(),
            kind: match l.kind {
                ListKind::Playlist => "playlist".into(),
                ListKind::Crate => "crate".into(),
            },
            tracks: l.tracks.clone(),
            folder: l.folder,
            linked: l.linked.clone(),
        })
        .collect();
    let whole = scope.lists.is_none();
    ExportFile {
        format: FORMAT.into(),
        version: VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        exported_at: crate::now_secs(),
        music_folders: lib.folders.clone(),
        tracks: tracks
            .iter()
            .map(|t| {
                let mut track = (*t).clone();
                track.search_text.clear();
                ExportTrack {
                    relative: relative_to(&t.path, &lib.folders),
                    track,
                }
            })
            .collect(),
        lists,
        history: lib
            .history()
            .iter()
            .filter(|h| ids.contains(&h.track))
            .copied()
            .collect(),
        list_folders: if whole {
            lib.list_folders().to_vec()
        } else {
            Vec::new()
        },
        smart_lists: if whole {
            lib.smart_lists().to_vec()
        } else {
            Vec::new()
        },
        history_breaks: if whole {
            lib.history_breaks.clone()
        } else {
            Vec::new()
        },
        volumes: if whole {
            lib.volumes().to_vec()
        } else {
            Vec::new()
        },
        folder_view: if whole {
            lib.setting::<Vec<PathBuf>>(crate::organize::FOLDER_VIEW)
        } else {
            None
        },
    }
}

/// The export as pretty JSON.
pub fn to_json(lib: &Library, scope: &Scope) -> Result<String> {
    Ok(serde_json::to_string_pretty(&build(lib, scope))?)
}

/// Read an export (any program can do the same with the format description).
pub fn read_json(text: &str) -> Result<ExportFile> {
    let f: ExportFile = serde_json::from_str(text)?;
    if f.format != FORMAT {
        return Err(crate::LibraryError::Db(format!(
            "Keine CrateDeck-Bibliothek (format = {})",
            f.format
        )));
    }
    Ok(f)
}

impl ExportFile {
    /// An in-memory library with the exported content (ids kept). Tracks
    /// that are not at their absolute path are looked for relative to
    /// `new_folder` (moved music) when given.
    pub fn to_library(&self, new_folder: Option<&Path>) -> Library {
        let mut lib = Library::in_memory();
        let tracks: Vec<Track> = self
            .tracks
            .iter()
            .map(|e| {
                let mut t = e.track.clone();
                if let (Some(dir), Some(rel)) = (new_folder, &e.relative) {
                    if !t.path.exists() {
                        t.path = rel
                            .path
                            .split('/')
                            .fold(dir.to_path_buf(), |p, c| p.join(c));
                    }
                }
                t.update_search_text();
                t
            })
            .collect();
        for t in tracks {
            lib.import_track(t);
        }
        for l in &self.lists {
            lib.import_list(TrackList {
                id: l.id,
                name: l.name.clone(),
                kind: if l.kind == "crate" {
                    ListKind::Crate
                } else {
                    ListKind::Playlist
                },
                tracks: l.tracks.clone(),
                folder: l.folder,
                linked: l.linked.clone(),
            });
        }
        lib.import_history(&self.history);
        for f in &self.list_folders {
            lib.import_list_folder(f.clone());
        }
        for m in &self.smart_lists {
            lib.import_smart(m.clone());
        }
        for b in &self.history_breaks {
            lib.history_breaks.push(*b);
            lib.write(crate::store::WriteOp::AddHistoryBreak(*b));
        }
        for v in &self.volumes {
            let _ = lib.put_volume(v.clone());
        }
        if let Some(roots) = &self.folder_view {
            let _ = lib.set_setting(crate::organize::FOLDER_VIEW, roots);
        }
        lib.folders = self.music_folders.clone();
        lib
    }
}

/// CSV column names.
pub const CSV_COLUMNS: [&str; 22] = [
    "id",
    "path",
    "relative_path",
    "title",
    "artist",
    "album",
    "genre",
    "comment",
    "bpm",
    "key",
    "duration_sec",
    "rating",
    "play_count",
    "last_played",
    "added",
    "file_size",
    "loudness_lufs",
    "grid_source",
    "grid_locked",
    "mix_in_sec",
    "mix_out_sec",
    "stems_cached",
];

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r', ';']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// The track columns as CSV (UTF-8 with BOM, comma separated, RFC 4180).
pub fn to_csv(lib: &Library, scope: &Scope) -> String {
    let mut out = String::from("\u{feff}");
    out.push_str(&CSV_COLUMNS.join(","));
    out.push_str("\r\n");
    let opt = |v: Option<f64>| v.map(|x| x.to_string()).unwrap_or_default();
    for t in selected(lib, scope) {
        let rel = relative_to(&t.path, &lib.folders)
            .map(|r| r.path)
            .unwrap_or_default();
        let row = [
            t.id.to_string(),
            t.path.to_string_lossy().into_owned(),
            rel,
            t.title.clone(),
            t.artist.clone(),
            t.album.clone(),
            t.genre.clone(),
            t.comment.clone(),
            format!("{:.3}", t.bpm),
            t.key.clone(),
            format!("{:.3}", t.duration),
            t.rating.to_string(),
            t.play_count.to_string(),
            t.last_played.map(|v| v.to_string()).unwrap_or_default(),
            t.added.to_string(),
            t.file_size.to_string(),
            opt(t.loudness),
            format!("{:?}", t.grid_source).to_lowercase(),
            t.grid_locked.to_string(),
            opt(t.mix_in),
            opt(t.mix_out),
            t.stems_cached.to_string(),
        ];
        out.push_str(
            &row.iter()
                .map(|f| csv_field(f))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push_str("\r\n");
    }
    out
}

impl Library {
    /// Add a track with its own id (importers; the id space continues
    /// after it).
    pub fn import_track(&mut self, mut t: Track) {
        t.update_search_text();
        self.next_id = self.next_id.max(t.id + 1);
        self.write(crate::store::WriteOp::PutTracks(vec![t.clone()]));
        self.insert_mem(t);
    }

    /// Add a list with its own id (importers).
    pub fn import_list(&mut self, l: TrackList) {
        self.next_id = self.next_id.max(l.id + 1);
        self.write(crate::store::WriteOp::PutList(l.clone()));
        self.lists.retain(|x| x.id != l.id);
        self.lists.push(l);
        self.lists.sort_by_key(|l| l.id);
    }

    /// Add a playlist folder with its own id (importers).
    pub fn import_list_folder(&mut self, f: ListFolder) {
        self.next_id = self.next_id.max(f.id + 1);
        self.write(crate::store::WriteOp::PutListFolder(f.clone()));
        self.list_folders.retain(|x| x.id != f.id);
        self.list_folders.push(f);
    }

    /// Add a smart playlist with its own id (importers).
    pub fn import_smart(&mut self, m: SmartList) {
        self.next_id = self.next_id.max(m.id + 1);
        self.write(crate::store::WriteOp::PutSmart(m.clone()));
        self.smart.retain(|x| x.id != m.id);
        self.smart.push(m);
    }

    /// Append history entries (importers).
    pub fn import_history(&mut self, h: &[HistoryEntry]) {
        for e in h {
            self.history.push(*e);
            self.write(crate::store::WriteOp::AddHistory(*e));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GridSource, HotCue, HOT_CUE_COLORS};

    fn sample() -> Library {
        let mut lib = Library::in_memory();
        lib.folders = vec![PathBuf::from("/music"), PathBuf::from("/music/house")];
        let mut a = Track {
            path: "/music/house/deep/A, \"quoted\".mp3".into(),
            title: "A, \"quoted\"".into(),
            artist: "Ärtist".into(),
            bpm: 124.0,
            key: "8A".into(),
            duration: 300.0,
            grid_source: GridSource::Manual,
            grid_locked: true,
            mix_in: Some(8.0),
            mix_in_manual: true,
            mix_out: Some(280.0),
            phrases: vec![analysis::phrases::Phrase {
                start: 0.2,
                end: 60.2,
                kind: analysis::phrases::PhraseKind::Intro,
            }],
            vocals: Some(vec![(70.0, 95.5)]),
            overview: vec![0, 128, 255],
            ..Default::default()
        };
        a.hot_cues[2] = Some(HotCue {
            position: 32.5,
            color: HOT_CUE_COLORS[2],
            label: "Drop".into(),
        });
        a.grid = vec![
            analysis::grid::GridMarker {
                time: 0.2,
                beat: 0,
                bpm: 124.0,
            },
            analysis::grid::GridMarker {
                time: 31.17,
                beat: 64,
                bpm: 126.0,
            },
        ];
        let b = Track {
            path: "/elsewhere/B.flac".into(),
            title: "B".into(),
            ..Default::default()
        };
        let ids = lib.add_scanned(vec![a, b]).unwrap();
        let p = lib.create_list("Set", ListKind::Playlist).unwrap();
        lib.add_to_list(p, &[ids[1], ids[0], ids[1]]).unwrap();
        let c = lib.create_list("Crate", ListKind::Crate).unwrap();
        lib.add_to_list(c, &[ids[0]]).unwrap();
        lib.record_play(ids[0]).unwrap();
        // Version 2: folders, smart playlists, sessions, drives.
        let fo = lib.create_list_folder("Gigs", None).unwrap();
        lib.move_to_folder(p, Some(fo)).unwrap();
        lib.create_smart(crate::SmartList {
            name: "Fast".into(),
            folder: Some(fo),
            rules: "bpm:>=124".into(),
            limit: 10,
            ..Default::default()
        })
        .unwrap();
        lib.start_new_session().unwrap();
        lib.put_volume(VolumeRecord {
            root: "/music".into(),
            volume_id: "AB12".into(),
            label: "USB".into(),
            relative: "music".into(),
        })
        .unwrap();
        lib.set_folder_view(Path::new("/music"), true).unwrap();
        lib
    }

    #[test]
    fn json_round_trip_keeps_everything() {
        let lib = sample();
        let text = to_json(&lib, &Scope::default()).unwrap();
        let back = read_json(&text).unwrap();
        assert_eq!(back.version, VERSION);
        let copy = back.to_library(None);
        assert_eq!(copy.tracks(), lib.tracks(), "every field");
        assert_eq!(copy.lists(), lib.lists(), "order and repeats");
        assert_eq!(copy.history(), lib.history());
        assert_eq!(copy.list_folders(), lib.list_folders());
        assert_eq!(copy.smart_lists(), lib.smart_lists());
        assert_eq!(copy.sessions(), lib.sessions());
        assert_eq!(copy.history_breaks, lib.history_breaks);
        assert_eq!(copy.volumes(), lib.volumes());
        assert_eq!(copy.folder_view_roots(), lib.folder_view_roots());
        // Paths: absolute and relative to the closest music folder.
        let a = &back.tracks[0];
        assert_eq!(
            a.relative,
            Some(RelativePath {
                folder: "/music/house".into(),
                path: "deep/A, \"quoted\".mp3".into(),
            })
        );
        assert!(back.tracks[1].relative.is_none());
        // Moved music is found relative to the new folder.
        let moved = back.to_library(Some(Path::new("/new/place")));
        assert_eq!(
            moved.tracks()[0].path,
            Path::new("/new/place")
                .join("deep")
                .join("A, \"quoted\".mp3")
        );
    }

    #[test]
    fn version_1_files_still_load() {
        let lib = sample();
        let mut v: serde_json::Value =
            serde_json::from_str(&to_json(&lib, &Scope::default()).unwrap()).unwrap();
        let o = v.as_object_mut().unwrap();
        o.insert("version".into(), 1.into());
        for k in [
            "list_folders",
            "smart_lists",
            "history_breaks",
            "volumes",
            "folder_view",
        ] {
            o.remove(k);
        }
        for l in o["lists"].as_array_mut().unwrap() {
            l.as_object_mut().unwrap().remove("folder");
        }
        let back = read_json(&v.to_string()).unwrap();
        let copy = back.to_library(None);
        assert_eq!(copy.tracks(), lib.tracks());
        assert!(copy.list_folders().is_empty());
        assert_eq!(copy.lists().len(), 2);
    }

    #[test]
    fn selection_exports_one_playlist_and_csv_quotes() {
        let lib = sample();
        let set = lib.lists()[0].id;
        let f = build(&lib, &Scope::list(&lib, set));
        assert_eq!(f.lists.len(), 1);
        assert_eq!(f.tracks.len(), 2, "each track once");
        let csv = to_csv(&lib, &Scope::tracks(vec![lib.tracks()[0].id]));
        let lines: Vec<&str> = csv.trim_end().split("\r\n").collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("\u{feff}id,path,"));
        assert!(lines[1].contains("\"A, \"\"quoted\"\"\""), "{}", lines[1]);
        assert!(lines[1].contains(",124.000,8A,"));
        assert_eq!(lines[1].matches(',').count() - 3, CSV_COLUMNS.len() - 1);
    }
}
