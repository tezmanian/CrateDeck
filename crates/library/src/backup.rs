//! Backups of the library database.
//!
//! * once a day at start a consistent copy (`VACUUM INTO`) goes to
//!   `backups/library-<YYYY-MM-DD>.sqlite`; the newest [`KEEP`] are kept,
//! * a backup can be restored – the current state is saved first.

use std::path::{Path, PathBuf};

use crate::{Library, LibraryError, Result};

/// Daily backups kept.
pub const KEEP: usize = 5;

/// Prefix of the daily backups.
const DAILY: &str = "library-";
/// Prefix of the copies made before a restore.
const BEFORE_RESTORE: &str = "before-restore-";

/// A backup file.
#[derive(Debug, Clone, PartialEq)]
pub struct BackupInfo {
    /// The file.
    pub path: PathBuf,
    /// Date (and time for copies before a restore) from the file name.
    pub label: String,
    /// Tracks in it (None: not readable).
    pub tracks: Option<u64>,
    /// A copy made automatically before a restore.
    pub before_restore: bool,
}

/// Civil date (year, month, day) of a unix day number.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `YYYY-MM-DD` of unix seconds (UTC).
pub fn date_of(secs: u64) -> String {
    let (y, m, d) = civil((secs / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `YYYY-MM-DD_HHMMSS` of unix seconds (UTC).
pub fn stamp_of(secs: u64) -> String {
    let t = secs % 86_400;
    format!(
        "{}_{:02}{:02}{:02}",
        date_of(secs),
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}

/// Make today's backup in `dir` unless there is one already; keep the
/// newest [`KEEP`]. Returns the new file.
pub fn daily_backup(lib: &Library, dir: &Path, now_secs: u64) -> Result<Option<PathBuf>> {
    let file = dir.join(format!("{DAILY}{}.sqlite", date_of(now_secs)));
    if file.exists() {
        return Ok(None);
    }
    std::fs::create_dir_all(dir).map_err(|e| LibraryError::Db(e.to_string()))?;
    lib.backup_to(&file)?;
    prune(dir);
    Ok(Some(file))
}

fn is_daily(name: &str) -> bool {
    // library-YYYY-MM-DD.sqlite
    name.starts_with(DAILY) && name.ends_with(".sqlite") && name.len() == DAILY.len() + 10 + 7
}

/// Remove daily backups beyond the newest [`KEEP`] (and copies made before
/// a restore beyond the newest [`KEEP`]).
fn prune(dir: &Path) {
    for daily in [true, false] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    if daily {
                        is_daily(n)
                    } else {
                        n.starts_with(BEFORE_RESTORE) && n.ends_with(".sqlite")
                    }
                })
            })
            .collect();
        files.sort();
        while files.len() > KEEP {
            let f = files.remove(0);
            let _ = std::fs::remove_file(f);
        }
    }
}

/// Backups in `dir`, newest first.
pub fn list_backups(dir: &Path) -> Vec<BackupInfo> {
    let mut out: Vec<BackupInfo> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_name()?.to_str()?.to_string();
            let before = name.starts_with(BEFORE_RESTORE);
            if !(is_daily(&name) || before && name.ends_with(".sqlite")) {
                return None;
            }
            let label = name
                .trim_start_matches(DAILY)
                .trim_start_matches(BEFORE_RESTORE)
                .trim_end_matches(".sqlite")
                .replace('_', " ");
            Some(BackupInfo {
                tracks: crate::sqlite::track_count(&path),
                path,
                label,
                before_restore: before,
            })
        })
        .collect();
    out.sort_by(|a, b| b.label.cmp(&a.label));
    out
}

impl Library {
    /// Replace the library with a backup. The current state is saved to
    /// `dir/before-restore-<time>.sqlite` first (returned).
    pub fn restore_backup(&mut self, backup: &Path, dir: &Path) -> Result<PathBuf> {
        let path = self
            .storage_path()
            .map(Path::to_path_buf)
            .ok_or_else(|| LibraryError::Db("Keine SQLite-Bibliothek".into()))?;
        // Only a readable library with tracks table is accepted.
        if crate::sqlite::track_count(backup).is_none() {
            return Err(LibraryError::Db(format!(
                "{} ist keine lesbare CrateDeck-Bibliothek",
                backup.display()
            )));
        }
        let stamp = stamp_of(crate::now_secs());
        let mut safety = dir.join(format!("{BEFORE_RESTORE}{stamp}.sqlite"));
        let mut k = 2;
        while safety.exists() || safety == backup {
            safety = dir.join(format!("{BEFORE_RESTORE}{stamp}-{k}.sqlite"));
            k += 1;
        }
        std::fs::create_dir_all(dir).map_err(|e| LibraryError::Db(e.to_string()))?;
        self.backup_to(&safety)?;
        prune(dir);
        let part = path.with_extension("sqlite.restore");
        std::fs::copy(backup, &part).map_err(|e| LibraryError::Db(e.to_string()))?;
        // Close the current database (the writer writes what is queued).
        *self = Library::in_memory();
        for ext in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
        std::fs::rename(&part, &path).map_err(|e| LibraryError::Db(e.to_string()))?;
        *self = Library::open(&path)?;
        Ok(safety)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ListKind, Track};

    #[test]
    fn dates() {
        assert_eq!(date_of(0), "1970-01-01");
        assert_eq!(date_of(1_733_400_000), "2024-12-05");
        assert_eq!(date_of(951_782_400), "2000-02-29");
        assert_eq!(stamp_of(1_733_400_000 + 3_661), "2024-12-05_130101");
    }

    #[test]
    fn daily_backups_rotate_and_restore_brings_the_old_state_back() {
        let dir = std::env::temp_dir().join(format!("cratedeck_bak_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let backups = dir.join("backups");
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.add_scanned(vec![Track {
            path: "/m/a.mp3".into(),
            title: "A".into(),
            ..Default::default()
        }])
        .unwrap();
        let day = 1_733_400_000;
        let first = daily_backup(&lib, &backups, day).unwrap().expect("made");
        assert!(
            daily_backup(&lib, &backups, day).unwrap().is_none(),
            "once a day"
        );
        for k in 1..8 {
            daily_backup(&lib, &backups, day + k * 86_400).unwrap();
        }
        let list = list_backups(&backups);
        assert_eq!(list.len(), KEEP);
        assert!(!first.exists(), "oldest removed");
        assert_eq!(list[0].tracks, Some(1));
        // Change, then restore the backup with one track.
        let l = lib.create_list("New", ListKind::Playlist).unwrap();
        lib.add_scanned(vec![Track {
            path: "/m/b.mp3".into(),
            title: "B".into(),
            ..Default::default()
        }])
        .unwrap();
        assert_eq!(lib.len(), 2);
        let safety = lib.restore_backup(&list[0].path, &backups).unwrap();
        assert_eq!(lib.len(), 1);
        assert!(lib.list(l).is_none());
        // The state before the restore was saved and can be restored too.
        assert_eq!(crate::sqlite::track_count(&safety), Some(2));
        assert!(list_backups(&backups).iter().any(|b| b.before_restore));
        lib.restore_backup(&safety, &backups).unwrap();
        assert_eq!(lib.len(), 2);
        drop(lib);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backups_keep_folders_smart_lists_sessions_and_drives() {
        let dir = std::env::temp_dir().join(format!("cratedeck_bak2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let f = lib.create_list_folder("Gigs", None).unwrap();
        let l = lib.create_list("Set", ListKind::Crate).unwrap();
        lib.move_to_folder(l, Some(f)).unwrap();
        lib.create_smart(crate::SmartList {
            name: "Fast".into(),
            rules: "bpm:>=128".into(),
            ..Default::default()
        })
        .unwrap();
        lib.start_new_session().unwrap();
        lib.put_volume(crate::VolumeRecord {
            root: "/m".into(),
            volume_id: "X".into(),
            label: "USB".into(),
            relative: "m".into(),
        })
        .unwrap();
        let t = lib
            .add_scanned(vec![crate::Track {
                path: "/m/p.mp3".into(),
                ..Default::default()
            }])
            .unwrap()[0];
        let ph = vec![analysis::phrases::Phrase {
            start: 0.0,
            end: 30.0,
            kind: analysis::phrases::PhraseKind::Intro,
        }];
        lib.set_phrases(t, ph.clone(), vec![9], false, 32).unwrap();
        lib.set_vocals(t, vec![(40.0, 50.0)]).unwrap();
        let copy = dir.join("copy.sqlite");
        lib.backup_to(&copy).unwrap();
        let back = Library::open(&copy).unwrap();
        assert_eq!(back.get(t).unwrap().phrases, ph);
        assert_eq!(back.get(t).unwrap().vocals, Some(vec![(40.0, 50.0)]));
        assert_eq!(back.list_folders(), lib.list_folders());
        assert_eq!(back.list(l).unwrap().folder, Some(f));
        assert_eq!(back.smart_lists(), lib.smart_lists());
        assert_eq!(back.history_breaks, lib.history_breaks);
        assert_eq!(back.volumes(), lib.volumes());
        drop((lib, back));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
