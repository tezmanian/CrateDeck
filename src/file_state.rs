//! Which track files exist: checked on a background thread every few
//! seconds (file checks on slow or sleeping drives must never block the
//! GUI or the audio thread). The GUI gets snapshots.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use library::{Library, TrackId};

/// How often all files are checked.
const EVERY: Duration = Duration::from_secs(20);

/// Result of one check.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileCheck {
    /// Tracks whose file is missing (drive connected or no drive known).
    pub missing: HashSet<TrackId>,
    /// Tracks on a drive that is not connected (not counted as missing).
    pub offline: HashSet<TrackId>,
}

/// What the checker needs per track.
pub type Job = (Vec<(TrackId, PathBuf)>, Vec<PathBuf>);

/// Split tracks into missing and offline: a track below one of the
/// `offline_roots` (music folders on a drive that is not connected) is
/// offline, otherwise missing if its file does not exist.
pub fn check(tracks: &[(TrackId, PathBuf)], offline_roots: &[PathBuf]) -> FileCheck {
    let mut out = FileCheck::default();
    for (id, p) in tracks {
        if offline_roots.iter().any(|r| p.starts_with(r)) {
            out.offline.insert(*id);
        } else if !p.is_file() {
            out.missing.insert(*id);
        }
    }
    out
}

/// File states of the library (GUI side).
pub struct FileState {
    /// Last result.
    pub now: Arc<FileCheck>,
    /// Changes with every new result (view caching).
    pub revision: u64,
    tx: Sender<Job>,
    rx: Receiver<FileCheck>,
    last: Option<Instant>,
    busy: bool,
    /// Ask for a check at the next tick.
    pub dirty: bool,
}

impl FileState {
    /// Start the checker thread.
    pub fn new(ctx: eframe::egui::Context) -> Self {
        let (tx, jobs) = crossbeam_channel::unbounded::<Job>();
        let (done, rx) = crossbeam_channel::unbounded();
        std::thread::Builder::new()
            .name("file-check".into())
            .spawn(move || {
                for (tracks, offline) in jobs {
                    if done.send(check(&tracks, &offline)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .ok();
        Self {
            now: Arc::new(FileCheck::default()),
            revision: 0,
            tx,
            rx,
            last: None,
            busy: false,
            dirty: true,
        }
    }

    /// Per frame: pick up results, start the next check when due.
    pub fn tick(&mut self, lib: &Library, offline_roots: &[PathBuf]) -> bool {
        let mut changed = false;
        while let Ok(r) = self.rx.try_recv() {
            self.busy = false;
            if *self.now != r {
                self.now = Arc::new(r);
                self.revision += 1;
                changed = true;
            }
        }
        let due = self.last.is_none_or(|t| t.elapsed() >= EVERY) || self.dirty;
        if due && !self.busy {
            let tracks: Vec<(TrackId, PathBuf)> = lib
                .tracks()
                .iter()
                .map(|t| (t.id, t.path.clone()))
                .collect();
            if self.tx.send((tracks, offline_roots.to_vec())).is_ok() {
                self.busy = true;
            }
            self.last = Some(Instant::now());
            self.dirty = false;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_offline_are_told_apart() {
        let d = std::env::temp_dir().join(format!("cratedeck_fstate_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let here = d.join("here.mp3");
        std::fs::write(&here, b"x").unwrap();
        let tracks = vec![
            (1, here),
            (2, d.join("gone.mp3")),
            (3, PathBuf::from("X:/Music/a.mp3")),
        ];
        let r = check(&tracks, &[PathBuf::from("X:/Music")]);
        assert_eq!(r.missing, [2].into_iter().collect());
        assert_eq!(r.offline, [3].into_iter().collect());
        let _ = std::fs::remove_dir_all(&d);
    }
}
