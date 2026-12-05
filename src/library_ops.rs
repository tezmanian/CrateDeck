//! Library actions of the browser on one or many tracks: analyse, stems,
//! Automix, lists, remove, missing files.

use std::path::PathBuf;

use eframe::egui;
use library::TrackId;

use crate::app::CrateDeckApp;
use crate::i18n::tr;

impl CrateDeckApp {
    /// Per frame: file states, results of a search for moved files.
    pub fn library_tick(&mut self) {
        let roots = self.offline_roots();
        // The demo collection has made-up paths: no file checks there.
        if !self.demo_mode && self.files.tick(&self.library, &roots) {
            self.invalidate_view();
        }
        if let Some(rx) = &self.browser.relink {
            if let Ok(found) = rx.try_recv() {
                self.browser.relink = None;
                let mut n = 0;
                for (id, p) in found {
                    if self.library.relocate(id, &p).is_ok() {
                        self.covers.forget(id);
                        n += 1;
                    }
                }
                self.files.dirty = true;
                self.invalidate_view();
                self.set_status(
                    tf!(
                        "{n} verschobene Dateien wiedergefunden",
                        "{n} moved files found again"
                    ),
                    false,
                );
            }
        }
    }

    /// Find the vocal regions of tracks from their cached vocal stems (in
    /// the background; tracks on disconnected drives are skipped).
    pub fn queue_vocals(&mut self, ids: &[TrackId], ctx: &egui::Context) {
        let tracks: Vec<library::Track> = ids
            .iter()
            .filter(|id| self.vocals_jobs.insert(**id))
            .filter_map(|id| self.library.get(*id).cloned())
            .filter(|t| t.stems_cached && !crate::drives::is_offline(&t.path))
            .collect();
        crate::workers::spawn_vocals(tracks, self.tx.clone(), ctx.clone());
    }

    /// Once after the start: vocals of tracks that got stems before.
    pub fn vocals_tick(&mut self, ctx: &egui::Context) {
        if self.vocals_scanned || self.demo_mode {
            return;
        }
        self.vocals_scanned = true;
        let ids = self.library.vocals_missing();
        self.queue_vocals(&ids, ctx);
    }

    /// Music folders on drives that are not connected.
    pub fn offline_roots(&self) -> Vec<PathBuf> {
        self.drives.now.offline.clone()
    }

    /// Per frame: results of the drive check.
    pub fn drives_tick(&mut self, ctx: &egui::Context) {
        if self.demo_mode {
            return;
        }
        self.drives
            .update(&self.library.folders, self.library.volumes());
        let Ok(c) = self.drives.rx.try_recv() else {
            return;
        };
        for r in &c.records {
            let _ = self.library.put_volume(r.clone());
        }
        let mut restart = false;
        // A drive came back under another letter / mount point.
        for (from, to) in &c.moved {
            let n = self.library.move_music_folder(from, to).unwrap_or(0);
            for f in &mut self.cfg.sample_folders {
                if let Ok(rest) = f.strip_prefix(from) {
                    *f = to.join(rest);
                }
            }
            self.sampler_save();
            let banks = crate::sampler_banks::relink_prefix(&crate::sampler::Bank::dir(), from, to)
                .unwrap_or(0);
            if banks > 0 {
                let name = self.sampler.bank.name.clone();
                if let Ok(b) = crate::sampler::Bank::load_from(&crate::sampler::Bank::dir(), &name)
                {
                    self.sampler.bank = b;
                    self.sampler_reload_all(ctx);
                }
            }
            self.set_status(
                tf!(
                    "Laufwerk jetzt unter {} – {n} Tracks und {banks} Sampler-Slots angepasst",
                    "Drive now at {} – {n} tracks and {banks} sampler slots updated",
                    to.display()
                ),
                false,
            );
            restart = true;
        }
        let before = std::mem::take(&mut self.drives.now);
        crate::drives::set_offline(&c.offline);
        // Unplugged: jobs on it pause (they report back as deferred).
        for (root, label) in c.offline.iter().zip(&c.offline_labels) {
            if !before.offline.contains(root) {
                let name = if label.is_empty() {
                    root.display().to_string()
                } else {
                    label.clone()
                };
                self.set_status(
                    tf!(
                        "Laufwerk ‚{name}‘ getrennt – Analyse und Stems dafür pausieren",
                        "Drive ‘{name}’ disconnected – analysis and stems for it are paused"
                    ),
                    true,
                );
            }
        }
        // Plugged in again (at the same or a new place – paths are already
        // rewritten): watch it, sync it, resume its jobs.
        for (root, label) in library::volumes::to_resume(&before, &c) {
            restart = true;
            let name = if label.is_empty() {
                self.library
                    .drive_label_of(&root)
                    .unwrap_or_else(|| root.display().to_string())
            } else {
                label
            };
            self.drives.syncing.push((root.clone(), name));
            crate::workers::spawn_import(root.clone(), self.tx.clone(), ctx.clone());
            self.resume_jobs(&root, ctx);
        }
        if restart {
            self.restart_watcher(ctx);
        }
        self.files.dirty = true;
        self.drives.now = c;
        self.invalidate_view();
    }

    /// Analysis and stem jobs paused for a drive start again.
    fn resume_jobs(&mut self, root: &std::path::Path, ctx: &egui::Context) {
        let opts = self.bpm_options();
        let (analyse, keep): (Vec<TrackId>, Vec<TrackId>) =
            std::mem::take(&mut self.drives.deferred_analysis)
                .into_iter()
                .partition(|id| {
                    self.library
                        .get(*id)
                        .is_some_and(|t| t.path.starts_with(root))
                });
        self.drives.deferred_analysis = keep;
        for id in analyse {
            if let Some(p) = self.library.get(id).map(|t| t.path.clone()) {
                self.analyzer.queue(id, p, opts, ctx);
            }
        }
        let (stems, keep): (Vec<TrackId>, Vec<TrackId>) =
            std::mem::take(&mut self.drives.deferred_stems)
                .into_iter()
                .partition(|id| {
                    self.library
                        .get(*id)
                        .is_some_and(|t| t.path.starts_with(root))
                });
        self.drives.deferred_stems = keep;
        let tracks: Vec<library::Track> = stems
            .iter()
            .filter_map(|id| self.library.get(*id).cloned())
            .collect();
        if !tracks.is_empty() {
            self.stem_batch.queue(tracks, self.stem_model());
        }
    }

    /// The import of `folder` was the quick sync after its drive came back:
    /// tell how many tracks are new. Returns false for a normal import.
    pub fn drive_synced(&mut self, folder: &std::path::Path, new: usize) -> bool {
        let Some(i) = self.drives.syncing.iter().position(|(f, _)| f == folder) else {
            return false;
        };
        let (_, name) = self.drives.syncing.remove(i);
        self.set_status(
            tf!(
                "Laufwerk ‚{name}‘ verbunden – {new} neue Tracks",
                "Drive ‘{name}’ connected – {new} new tracks"
            ),
            false,
        );
        true
    }

    /// The tracks an action on row `id` acts on (the selection, or the row).
    pub fn action_targets(&self, id: TrackId) -> Vec<TrackId> {
        self.browser.selection.targets(&self.browser.view, id)
    }

    /// Analyse tracks again.
    pub fn analyse_tracks(&mut self, ids: &[TrackId], ctx: &egui::Context) {
        for id in ids {
            if let Some(p) = self.library.get(*id).map(|t| t.path.clone()) {
                let opts = analysis::BpmOptions {
                    min_bpm: self.cfg.bpm_min,
                    ..Default::default()
                };
                self.analyzer.queue(*id, p, opts, ctx);
            }
        }
        self.set_status(
            tf!(
                "{} Tracks werden analysiert",
                "Analysing {} tracks",
                ids.len()
            ),
            false,
        );
    }

    /// Precompute stems.
    pub fn stems_for(&mut self, ids: &[TrackId]) {
        let tracks: Vec<library::Track> = ids
            .iter()
            .filter_map(|t| self.library.get(*t).cloned())
            .filter(|t| !t.stems_cached)
            .collect();
        self.set_status(
            tf!(
                "Stems für {} Tracks werden berechnet",
                "Computing stems for {} tracks",
                tracks.len()
            ),
            false,
        );
        self.stem_batch.queue(tracks, self.stem_model());
    }

    /// Add tracks to a list.
    pub fn add_to_list(&mut self, list: u64, ids: &[TrackId]) {
        let name = self
            .library
            .list(list)
            .map(|l| l.name.clone())
            .unwrap_or_default();
        let _ = self.library.add_to_list(list, ids);
        self.set_status(
            tf!(
                "{} Tracks zu „{name}“ hinzugefügt",
                "{} tracks added to “{name}”",
                ids.len()
            ),
            false,
        );
        self.invalidate_view();
    }

    /// Remove tracks from the library after the confirmation (files stay).
    pub fn remove_tracks(&mut self, ids: &[TrackId]) {
        let _ = self.library.remove(ids);
        self.set_status(
            tf!(
                "{} Tracks aus der Bibliothek entfernt (Dateien bleiben)",
                "{} tracks removed from the library (files stay)",
                ids.len()
            ),
            false,
        );
        self.invalidate_view();
    }

    /// "Find file …" for one missing track.
    pub fn locate_file(&mut self, id: TrackId) {
        let name = self
            .library
            .get(id)
            .and_then(|t| t.path.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_default();
        let Some(p) = rfd::FileDialog::new()
            .set_title(tf!("Datei suchen: {name}", "Find file: {name}"))
            .pick_file()
        else {
            return;
        };
        match self.library.relocate(id, &p) {
            Ok(()) => {
                self.covers.forget(id);
                self.files.dirty = true;
                self.invalidate_view();
                self.set_status(tr("Datei neu verknüpft"), false);
            }
            Err(e) => self.set_status(e.to_string(), true),
        }
    }

    /// "Search folder …": find all missing files below a folder in the
    /// background (by name, size and duration).
    pub fn search_moved_files(&mut self) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title(tr("Ordner nach verschobenen Dateien durchsuchen"))
            .pick_folder()
        else {
            return;
        };
        let wanted: Vec<library::relink::Wanted> = self
            .files
            .now
            .missing
            .iter()
            .filter_map(|id| self.library.get(*id))
            .map(library::relink::Wanted::of)
            .collect();
        if wanted.is_empty() {
            self.set_status(tr("Keine fehlenden Dateien"), false);
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(library::relink::find_moved(&wanted, &folder));
        });
        self.browser.relink = Some(rx);
        self.set_status(
            tr("Suche verschobene Dateien … (läuft im Hintergrund)"),
            false,
        );
    }
}
