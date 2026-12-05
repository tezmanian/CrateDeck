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

    /// Music folders on drives that are not connected.
    pub fn offline_roots(&self) -> Vec<PathBuf> {
        Vec::new()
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
