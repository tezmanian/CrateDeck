//! Missing files: point a track to its new file (everything that refers to
//! the track – lists, cues, grid, stems – keeps working because the id
//! stays), and find moved files in a folder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::{Library, LibraryError, Result, Track, TrackId};

/// Tracks whose file does not exist (I/O: run it in the background).
pub fn missing_files(tracks: &[(TrackId, PathBuf)]) -> Vec<TrackId> {
    tracks
        .iter()
        .filter(|(_, p)| !p.is_file())
        .map(|(id, _)| *id)
        .collect()
}

/// What a missing track looked like (from the library).
#[derive(Debug, Clone)]
pub struct Wanted {
    /// Track id.
    pub id: TrackId,
    /// File name (lower case).
    pub name: String,
    /// File size in bytes (0 = unknown).
    pub size: u64,
    /// Duration in seconds.
    pub duration: f64,
}

impl Wanted {
    /// From a track.
    pub fn of(t: &Track) -> Self {
        Self {
            id: t.id,
            name: t
                .path
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default(),
            size: t.file_size,
            duration: t.duration,
        }
    }
}

fn duration_of(p: &Path) -> Option<f64> {
    use lofty::prelude::*;
    let f = std::panic::catch_unwind(|| lofty::read_from_path(p))
        .ok()?
        .ok()?;
    Some(f.properties().duration().as_secs_f64())
}

fn close(a: f64, b: f64) -> bool {
    a <= 0.0 || b <= 0.0 || (a - b).abs() <= 1.5
}

/// Look for moved files below `folder`: first by file name (checked by size
/// or duration), then by size and duration for renamed files. Returns
/// (track, new path) for each one found (each file used once).
pub fn find_moved(wanted: &[Wanted], folder: &Path) -> Vec<(TrackId, PathBuf)> {
    let files = crate::scan::find_audio_files(folder, None);
    let mut by_name: HashMap<String, Vec<&PathBuf>> = HashMap::new();
    let mut by_size: HashMap<u64, Vec<&PathBuf>> = HashMap::new();
    for f in &files {
        if let Some(n) = f.file_name() {
            by_name
                .entry(n.to_string_lossy().to_lowercase())
                .or_default()
                .push(f);
        }
        if let Ok(m) = std::fs::metadata(f) {
            by_size.entry(m.len()).or_default().push(f);
        }
    }
    let mut used: std::collections::HashSet<PathBuf> = Default::default();
    let mut out = Vec::new();
    for w in wanted {
        let size_ok = |p: &Path| {
            w.size == 0
                || std::fs::metadata(p)
                    .map(|m| m.len() == w.size)
                    .unwrap_or(false)
        };
        let by_name_hit = by_name.get(&w.name).and_then(|c| {
            c.iter()
                .find(|p| {
                    !used.contains(**p)
                        && (size_ok(p) || duration_of(p).is_some_and(|d| close(d, w.duration)))
                })
                .map(|p| (*p).clone())
        });
        let hit = by_name_hit.or_else(|| {
            if w.size == 0 {
                return None;
            }
            by_size.get(&w.size).and_then(|c| {
                c.iter()
                    .find(|p| {
                        !used.contains(**p)
                            && (w.duration <= 0.0
                                || duration_of(p).is_some_and(|d| close(d, w.duration)))
                    })
                    .map(|p| (*p).clone())
            })
        });
        if let Some(p) = hit {
            used.insert(p.clone());
            out.push((w.id, p));
        }
    }
    out
}

impl Library {
    /// Point a track to a new file. Lists, cues, grid, stems and history
    /// stay (they refer to the id). Fails if another track has that file.
    pub fn relocate(&mut self, id: TrackId, to: &Path) -> Result<()> {
        if let Some(other) = self.find_by_path(to).map(|t| t.id) {
            if other != id {
                return Err(LibraryError::Db(format!(
                    "{} gehört schon zu einem anderen Track",
                    to.display()
                )));
            }
            return Ok(());
        }
        let Some(old) = self.get(id).map(|t| t.path.clone()) else {
            return Ok(());
        };
        let size = std::fs::metadata(to).map(|m| m.len()).ok();
        self.by_path.remove(&old);
        self.by_path.insert(to.to_path_buf(), id);
        self.update(id, |t| {
            t.path = to.to_path_buf();
            if let Some(s) = size.filter(|s| *s > 0) {
                t.file_size = s;
            }
        })
    }

    /// Replace a path prefix in every track (a drive or folder moved).
    /// Returns how many tracks changed.
    pub fn relocate_prefix(&mut self, from: &Path, to: &Path) -> Result<usize> {
        let moves: Vec<(TrackId, PathBuf)> = self
            .tracks()
            .iter()
            .filter_map(|t| {
                t.path
                    .strip_prefix(from)
                    .ok()
                    .map(|rest| (t.id, to.join(rest)))
            })
            .collect();
        let mut n = 0;
        for (id, p) in moves {
            if self.find_by_path(&p).is_none() {
                let old = self.get(id).map(|t| t.path.clone());
                if let Some(o) = old {
                    self.by_path.remove(&o);
                }
                self.by_path.insert(p.clone(), id);
                self.update(id, |t| t.path = p)?;
                n += 1;
            }
        }
        for f in &mut self.folders {
            if let Ok(rest) = f.strip_prefix(from) {
                *f = to.join(rest);
            }
        }
        self.write(crate::store::WriteOp::SetFolders(self.folders.clone()));
        // Crates connected to a folder follow it.
        let mut moved_lists = Vec::new();
        for l in &mut self.lists {
            if let Some(rest) = l.linked.as_ref().and_then(|d| d.strip_prefix(from).ok()) {
                l.linked = Some(to.join(rest));
                moved_lists.push(l.clone());
            }
        }
        for l in moved_lists {
            self.write(crate::store::WriteOp::PutList(l));
        }
        // The folder view follows too.
        if let Some(roots) = self.setting::<Vec<PathBuf>>(crate::organize::FOLDER_VIEW) {
            let roots: Vec<PathBuf> = roots
                .into_iter()
                .map(|r| r.strip_prefix(from).map(|rest| to.join(rest)).unwrap_or(r))
                .collect();
            self.set_setting(crate::organize::FOLDER_VIEW, &roots)?;
        }
        self.revision += 1;
        Ok(n)
    }
}

impl Library {
    /// New files that appeared in a watched folder: a track whose file is
    /// gone and that has the same file name and size takes the new file
    /// (a move inside the music folders keeps cues and list entries).
    /// Returns the files that are really new.
    pub fn adopt_moved_files(&mut self, files: Vec<PathBuf>) -> Vec<PathBuf> {
        let mut rest = Vec::new();
        for f in files {
            if self.find_by_path(&f).is_some() {
                continue;
            }
            let name = f
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
            let found: Vec<TrackId> = self
                .tracks()
                .iter()
                .filter(|t| {
                    t.path
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().to_lowercase() == name)
                        && (t.file_size == 0 || t.file_size == size)
                        && !t.path.is_file()
                })
                .map(|t| t.id)
                .collect();
            match found.as_slice() {
                [id] if self.relocate(*id, &f).is_ok() => {}
                _ => rest.push(f),
            }
        }
        rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HotCue, ListKind, HOT_CUE_COLORS};

    #[test]
    fn files_moved_inside_watched_folders_keep_their_track() {
        let d = std::env::temp_dir().join(format!("cratedeck_adopt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::create_dir_all(d.join("b")).unwrap();
        let mut lib = Library::in_memory();
        let ids = lib
            .add_scanned(vec![Track {
                path: d.join("a").join("Song.mp3"),
                title: "S".into(),
                file_size: 10,
                ..Default::default()
            }])
            .unwrap();
        // Moved: the old file is gone, the new one has the same size.
        let moved = d.join("b").join("Song.mp3");
        std::fs::write(&moved, [0u8; 10]).unwrap();
        let fresh = d.join("b").join("New.mp3");
        std::fs::write(&fresh, [0u8; 5]).unwrap();
        let rest = lib.adopt_moved_files(vec![moved.clone(), fresh.clone()]);
        assert_eq!(rest, vec![fresh]);
        assert_eq!(lib.get(ids[0]).unwrap().path, moved);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_moved_file_is_found_and_everything_stays() {
        let d = std::env::temp_dir().join(format!("cratedeck_relink_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("old")).unwrap();
        std::fs::create_dir_all(d.join("new/sub")).unwrap();
        let old = d.join("old").join("Track.mp3");
        std::fs::write(&old, vec![7u8; 1234]).unwrap();
        // A renamed file with the same size, and a decoy with the same name.
        let renamed_src = d.join("old").join("Other.mp3");
        std::fs::write(&renamed_src, vec![1u8; 999]).unwrap();
        let mut lib = Library::in_memory();
        let ids = lib
            .add_scanned(vec![
                Track {
                    path: old.clone(),
                    title: "T".into(),
                    file_size: 1234,
                    ..Default::default()
                },
                Track {
                    path: renamed_src.clone(),
                    title: "O".into(),
                    file_size: 999,
                    ..Default::default()
                },
            ])
            .unwrap();
        let (a, b) = (ids[0], ids[1]);
        lib.set_cues(
            a,
            2.0,
            [Some(5.0), None, None, None, None, None, None, None],
        )
        .unwrap();
        lib.update(a, |t| t.rating = 5).unwrap();
        let l = lib.create_list("Set", ListKind::Playlist).unwrap();
        lib.add_to_list(l, &[a, b, a]).unwrap();
        // Move both away.
        std::fs::rename(&old, d.join("new/sub/Track.mp3")).unwrap();
        std::fs::rename(&renamed_src, d.join("new/Renamed.mp3")).unwrap();
        std::fs::write(d.join("new/track.mp3.bak"), b"x").unwrap();
        let wanted: Vec<Wanted> = [a, b]
            .iter()
            .map(|id| Wanted::of(lib.get(*id).unwrap()))
            .collect();
        let missing = missing_files(&[(a, old.clone()), (b, renamed_src.clone())]);
        assert_eq!(missing, vec![a, b]);
        let found = find_moved(&wanted, &d.join("new"));
        assert_eq!(found.len(), 2);
        for (id, p) in found {
            lib.relocate(id, &p).unwrap();
        }
        let t = lib.get(a).unwrap();
        assert_eq!(t.path, d.join("new/sub/Track.mp3"));
        assert_eq!((t.rating, t.cue_point), (5, 2.0));
        assert_eq!(
            t.hot_cues[0],
            Some(HotCue {
                position: 5.0,
                color: HOT_CUE_COLORS[0],
                label: String::new()
            })
        );
        assert_eq!(lib.get(b).unwrap().path, d.join("new/Renamed.mp3"));
        assert_eq!(lib.list(l).unwrap().tracks, vec![a, b, a]);
        assert!(lib.find_by_path(&old).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn prefix_moves_change_tracks_and_folders() {
        let mut lib = Library::in_memory();
        lib.folders = vec!["E:/Music".into()];
        lib.add_scanned(vec![Track {
            path: "E:/Music/House/a.mp3".into(),
            ..Default::default()
        }])
        .unwrap();
        assert_eq!(
            lib.relocate_prefix(Path::new("E:/Music"), Path::new("F:/Music"))
                .unwrap(),
            1
        );
        assert_eq!(
            lib.tracks()[0].path,
            Path::new("F:/Music").join("House/a.mp3")
        );
        assert_eq!(lib.folders, vec![PathBuf::from("F:/Music")]);
        assert!(lib
            .find_by_path(&Path::new("F:/Music").join("House/a.mp3"))
            .is_some());
    }
}
