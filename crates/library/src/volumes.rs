//! Drives that come and go: which music folder is on which drive, whether
//! the drive is connected, and where a drive that got a new letter or
//! mount point is now. Pure logic; the app reads the mounted drives from
//! the system and passes them in.

use std::path::{Path, PathBuf};

use crate::store::WriteOp;
use crate::{Library, Result, VolumeRecord};

/// A mounted drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// Volume serial / UUID.
    pub id: String,
    /// Name of the drive.
    pub label: String,
    /// Where it is mounted (`E:\`, `/media/me/USB`, `/Volumes/USB`).
    pub mount: PathBuf,
}

/// The mount that holds `path` (the longest matching mount point).
pub fn mount_of<'a>(path: &Path, mounts: &'a [Mount]) -> Option<&'a Mount> {
    mounts
        .iter()
        .filter(|m| starts_with_ci(path, &m.mount))
        .max_by_key(|m| m.mount.as_os_str().len())
}

/// `starts_with`, case-insensitive on Windows (drive letters).
fn starts_with_ci(path: &Path, prefix: &Path) -> bool {
    if cfg!(windows) {
        let p = path.to_string_lossy().to_lowercase();
        let q = prefix.to_string_lossy().to_lowercase();
        let q = q.trim_end_matches(['\\', '/']);
        p == q || p.starts_with(&format!("{q}\\")) || p.starts_with(&format!("{q}/"))
    } else {
        path.starts_with(prefix)
    }
}

fn relative_to(path: &Path, mount: &Path) -> PathBuf {
    if let Ok(r) = path.strip_prefix(mount) {
        return r.to_path_buf();
    }
    // Case-insensitive fallback (Windows).
    let n = mount.to_string_lossy().trim_end_matches(['\\', '/']).len();
    let s = path.to_string_lossy();
    PathBuf::from(s.get(n..).unwrap_or("").trim_start_matches(['\\', '/']))
}

/// State of the drives of the music folders.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DriveCheck {
    /// Music folders whose drive is not connected.
    pub offline: Vec<PathBuf>,
    /// Name of the drive of each offline folder (same order).
    pub offline_labels: Vec<String>,
    /// Folders whose drive is back under another letter / mount point:
    /// (old folder, new folder).
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// Drive records to store (new or changed).
    pub records: Vec<VolumeRecord>,
}

/// Check the music folders against the mounted drives. `exists` tells if
/// a folder is there (a closure, so tests can simulate drives).
pub fn check(
    folders: &[PathBuf],
    records: &[VolumeRecord],
    mounts: &[Mount],
    exists: &dyn Fn(&Path) -> bool,
) -> DriveCheck {
    let mut out = DriveCheck::default();
    for root in folders {
        let rec = records.iter().find(|r| &r.root == root);
        if exists(root) {
            if let Some(m) = mount_of(root, mounts) {
                let new = VolumeRecord {
                    root: root.clone(),
                    volume_id: m.id.clone(),
                    label: m.label.clone(),
                    relative: relative_to(root, &m.mount),
                };
                if rec != Some(&new) && !m.id.is_empty() {
                    out.records.push(new);
                }
            }
            continue;
        }
        match rec {
            Some(r) => match mounts
                .iter()
                .find(|m| !r.volume_id.is_empty() && m.id == r.volume_id)
            {
                // The drive is there: at another place, or the folder is
                // really gone (then its tracks are "missing", not offline).
                Some(m) => {
                    let candidate = m.mount.join(&r.relative);
                    if &candidate != root && exists(&candidate) {
                        out.moved.push((root.clone(), candidate));
                    }
                }
                None => {
                    out.offline.push(root.clone());
                    out.offline_labels.push(r.label.clone());
                }
            },
            // Unknown drive: offline if no mounted drive holds the path.
            None => {
                if mount_of(root, mounts).is_none() {
                    out.offline.push(root.clone());
                    out.offline_labels.push(String::new());
                }
            }
        }
    }
    out
}

/// Folders to resume paused jobs for and to sync after a check: folders
/// that were offline and are back (at the same place), and folders whose
/// drive came back under another letter / mount point – those at their
/// *new* path. Each with the drive name if known (else empty).
pub fn to_resume(before: &DriveCheck, now: &DriveCheck) -> Vec<(PathBuf, String)> {
    let label_of = |root: &Path| {
        before
            .offline
            .iter()
            .position(|r| r == root)
            .and_then(|i| before.offline_labels.get(i).cloned())
            .unwrap_or_default()
    };
    let mut out: Vec<(PathBuf, String)> = Vec::new();
    for (from, to) in &now.moved {
        if !out.iter().any(|(p, _)| p == to) {
            out.push((to.clone(), label_of(from)));
        }
    }
    for root in &before.offline {
        let moved = now.moved.iter().any(|(f, _)| f == root);
        if !moved && !now.offline.contains(root) && !out.iter().any(|(p, _)| p == root) {
            out.push((root.clone(), label_of(root)));
        }
    }
    out
}

impl Library {
    /// Known drives of the music folders.
    pub fn volumes(&self) -> &[VolumeRecord] {
        &self.volumes
    }

    /// Store the drive of a music folder.
    pub fn put_volume(&mut self, rec: VolumeRecord) -> Result<()> {
        self.volumes.retain(|v| v.root != rec.root);
        self.write(WriteOp::PutVolume(rec.clone()));
        self.volumes.push(rec);
        Ok(())
    }

    /// A drive came back under a new letter / mount point: rewrite the
    /// paths of the folder and its tracks and the drive record.
    pub fn move_music_folder(&mut self, from: &Path, to: &Path) -> Result<usize> {
        let n = self.relocate_prefix(from, to)?;
        let recs: Vec<VolumeRecord> = self
            .volumes
            .iter()
            .filter(|v| v.root == from)
            .cloned()
            .collect();
        for mut r in recs {
            r.root = to.to_path_buf();
            self.write(WriteOp::PutVolume(r.clone()));
            self.volumes.retain(|v| v.root != from);
            self.volumes.push(r);
        }
        Ok(n)
    }

    /// Name of the drive a track is on (for "drive … is not connected").
    pub fn drive_label_of(&self, path: &Path) -> Option<String> {
        self.volumes
            .iter()
            .filter(|v| path.starts_with(&v.root))
            .max_by_key(|v| v.root.as_os_str().len())
            .map(|v| {
                if v.label.is_empty() {
                    v.root.display().to_string()
                } else {
                    v.label.clone()
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Track;
    use std::collections::HashSet;
    use std::sync::Mutex;

    fn m(id: &str, at: &str) -> Mount {
        Mount {
            id: id.into(),
            label: format!("Drive {id}"),
            mount: at.into(),
        }
    }

    #[test]
    fn drive_disappears_reappears_and_moves() {
        let root = PathBuf::from("/media/usb1/Music");
        let present: Mutex<HashSet<PathBuf>> = Mutex::new(HashSet::new());
        let exists = |p: &Path| present.lock().unwrap().contains(p);
        let folders = vec![root.clone()];

        // Connected: the drive record is made.
        present.lock().unwrap().insert(root.clone());
        let c = check(&folders, &[], &[m("AB12", "/media/usb1")], &exists);
        assert!(c.offline.is_empty());
        assert_eq!(c.records.len(), 1);
        let rec = c.records[0].clone();
        assert_eq!(rec.relative, PathBuf::from("Music"));
        // Same state again: nothing new to store.
        let c = check(
            &folders,
            std::slice::from_ref(&rec),
            &[m("AB12", "/media/usb1")],
            &exists,
        );
        assert_eq!(c, DriveCheck::default());

        // Unplugged: offline, not missing.
        present.lock().unwrap().clear();
        let c = check(
            &folders,
            std::slice::from_ref(&rec),
            &[m("SYS", "/")],
            &exists,
        );
        assert_eq!(c.offline, vec![root.clone()]);
        assert_eq!(c.offline_labels, vec!["Drive AB12".to_string()]);

        // Back under another mount point: the folder moves.
        let new_root = PathBuf::from("/media/usb2/Music");
        present.lock().unwrap().insert(new_root.clone());
        let c = check(
            &folders,
            std::slice::from_ref(&rec),
            &[m("SYS", "/"), m("AB12", "/media/usb2")],
            &exists,
        );
        assert!(c.offline.is_empty());
        assert_eq!(c.moved, vec![(root.clone(), new_root)]);

        // Drive there but the folder deleted: missing, not offline.
        present.lock().unwrap().clear();
        let c = check(&folders, &[rec], &[m("AB12", "/media/usb1")], &exists);
        assert!(c.offline.is_empty() && c.moved.is_empty());
    }

    #[test]
    fn back_at_the_same_or_a_new_place_resumes_and_syncs() {
        let (a, b, c) = (
            PathBuf::from("/media/usb1/Music"),
            PathBuf::from("/media/usb3/Sets"),
            PathBuf::from("/mnt/nas/Promos"),
        );
        let before = DriveCheck {
            offline: vec![a.clone(), b.clone(), c.clone()],
            offline_labels: vec!["USB".into(), "Stick".into(), String::new()],
            ..Default::default()
        };
        // a: back elsewhere; b: back at the same place; c: still away.
        let new_a = PathBuf::from("/media/usb2/Music");
        let now = DriveCheck {
            offline: vec![c.clone()],
            offline_labels: vec![String::new()],
            moved: vec![(a.clone(), new_a.clone())],
            records: Vec::new(),
        };
        assert_eq!(
            to_resume(&before, &now),
            vec![
                (new_a.clone(), "USB".to_string()),
                (b.clone(), "Stick".to_string())
            ]
        );
        // Offline -> moved -> at the new path, even if the folder was not
        // known as offline before (drive moved while CrateDeck was closed).
        let fresh = to_resume(&DriveCheck::default(), &now);
        assert_eq!(fresh, vec![(new_a, String::new())]);
        // Nothing changed: nothing to do.
        assert!(to_resume(
            &now,
            &DriveCheck {
                moved: Vec::new(),
                ..now.clone()
            }
        )
        .is_empty());
    }

    #[test]
    fn unknown_drive_is_offline_only_without_a_mount() {
        let f = vec![PathBuf::from("/mnt/x/Music")];
        let none = |_: &Path| false;
        assert_eq!(check(&f, &[], &[m("S", "/home")], &none).offline.len(), 1);
        assert!(check(&f, &[], &[m("S", "/")], &none).offline.is_empty());
    }

    #[test]
    fn real_folder_vanishes_and_comes_back_and_paths_follow() {
        let base = std::env::temp_dir().join(format!("cratedeck_vol_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (drive1, drive2) = (base.join("drive1"), base.join("drive2"));
        let root = drive1.join("Music");
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.mp3");
        std::fs::write(&file, b"x").unwrap();
        let mut lib = Library::in_memory();
        lib.add_folder(root.clone()).unwrap();
        let ids = lib
            .add_scanned(vec![Track {
                path: file.clone(),
                title: "A".into(),
                ..Default::default()
            }])
            .unwrap();
        let mounts = |at: &Path| vec![m("SYS", "/never"), m("USB", &at.to_string_lossy())];
        let real = |p: &Path| p.is_dir();
        let c = check(&lib.folders, lib.volumes(), &mounts(&drive1), &real);
        for r in c.records {
            lib.put_volume(r).unwrap();
        }
        assert_eq!(lib.drive_label_of(&file).as_deref(), Some("Drive USB"));
        // Unplugged.
        std::fs::rename(&drive1, base.join("away")).unwrap();
        let c = check(&lib.folders, lib.volumes(), &[m("SYS", "/never")], &real);
        assert_eq!(c.offline, vec![root.clone()]);
        // Back as another drive letter.
        std::fs::rename(base.join("away"), &drive2).unwrap();
        let c = check(&lib.folders, lib.volumes(), &mounts(&drive2), &real);
        assert_eq!(c.moved.len(), 1);
        let (from, to) = c.moved[0].clone();
        lib.move_music_folder(&from, &to).unwrap();
        assert_eq!(
            lib.get(ids[0]).unwrap().path,
            drive2.join("Music").join("a.mp3")
        );
        assert!(lib.folders.contains(&drive2.join("Music")));
        assert_eq!(lib.volumes()[0].root, drive2.join("Music"));
        let c = check(&lib.folders, lib.volumes(), &mounts(&drive2), &real);
        assert!(c.offline.is_empty() && c.moved.is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }
}
