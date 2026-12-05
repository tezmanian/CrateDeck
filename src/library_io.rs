//! Library storage in the app: opening (with the one-time takeover of an
//! old library in the background), daily backups, restoring a backup, the
//! full backup as ZIP and the open export (JSON/CSV).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

use library::{Library, StorageNotice};
use serde::{Deserialize, Serialize};

use crate::app::CrateDeckApp;
use crate::config;
use crate::i18n::tr;
use crate::sampler_banks::safe_entry_name;

/// File of the library.
pub fn library_path() -> PathBuf {
    config::data_dir().join("library.sqlite")
}

/// Folder of the library backups.
pub fn backups_dir() -> PathBuf {
    config::data_dir().join("backups")
}

/// The library being opened in the background (takeover of an old one).
pub struct LibraryOpening {
    progress: Arc<AtomicU32>,
    started: Instant,
    rx: Receiver<Result<Library, String>>,
}

impl LibraryOpening {
    /// Open `path` on a thread.
    pub fn start(path: PathBuf, ctx: eframe::egui::Context) -> Self {
        let progress = Arc::new(AtomicU32::new(0));
        let p = progress.clone();
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("library-open".into())
            .spawn(move || {
                let c = ctx.clone();
                let r = Library::open_with_progress(&path, &move |f| {
                    p.store(f.to_bits(), Ordering::Relaxed);
                    c.request_repaint();
                })
                .map_err(|e| e.to_string());
                let _ = tx.send(r);
                ctx.request_repaint();
            })
            .ok();
        Self {
            progress,
            started: Instant::now(),
            rx,
        }
    }

    /// Progress 0..1.
    pub fn progress(&self) -> f32 {
        f32::from_bits(self.progress.load(Ordering::Relaxed))
    }
}

/// Library dialogs and running jobs.
#[derive(Default)]
pub struct LibraryIo {
    /// Library opened in the background.
    pub opening: Option<LibraryOpening>,
    /// Export window open.
    pub export_open: bool,
    /// Export as JSON (else CSV).
    pub export_json: bool,
    /// Export only the current view (list / search result).
    pub export_view: bool,
    /// Backup asked to be restored (confirmation shown).
    pub confirm_restore: Option<PathBuf>,
    /// Full backup ZIP asked to be restored (confirmation shown).
    pub confirm_full_restore: Option<PathBuf>,
    /// A job writing a file: result for the status line.
    pub job: Option<Receiver<Result<String, String>>>,
}

// ---------------------------------------------------------------------------
// Full backup (ZIP)
// ---------------------------------------------------------------------------

/// Contents description of a full backup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Always "cratedeck-backup".
    pub format: String,
    /// Format version.
    pub version: u32,
    /// CrateDeck version that wrote it.
    pub app_version: String,
    /// When (unix seconds).
    pub created_at: u64,
    /// Entries in the ZIP.
    pub files: Vec<String>,
}

/// Largest library database accepted from a backup.
const MAX_LIBRARY: u64 = 4 * 1024 * 1024 * 1024;
/// Largest other file (settings, mappings, banks).
const MAX_SMALL: u64 = 16 * 1024 * 1024;
/// Most entries in a backup.
const MAX_ENTRIES: usize = 2_000;

/// Is a ZIP entry name allowed in a full backup? A plain file name, or
/// `midi/<name>.toml` / `samplers/<name>.toml` – never a drive, root or `..`.
pub fn safe_backup_name(name: &str) -> bool {
    let parts: Vec<&str> = name.split('/').collect();
    match parts.as_slice() {
        [one] => safe_entry_name(one),
        [dir, file] => {
            matches!(*dir, "midi" | "samplers") && safe_entry_name(file) && file.ends_with(".toml")
        }
        _ => false,
    }
}

fn toml_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "toml"))
        .collect();
    v.sort();
    v
}

/// Write a full backup: the library copy `library_copy` (consistent, made by
/// the library), `config.toml`, the MIDI mappings and the sampler banks
/// (TOML only – no audio, no stems, no music).
pub fn write_full_backup(
    library_copy: &Path,
    config_dir: &Path,
    banks_dir: &Path,
    zip_path: &Path,
) -> Result<Manifest, String> {
    let mut entries: Vec<(String, PathBuf)> = vec![("library.sqlite".into(), library_copy.into())];
    let cfg = config_dir.join("config.toml");
    if cfg.is_file() {
        entries.push(("config.toml".into(), cfg));
    }
    for (dir, prefix) in [
        (config_dir.join("midi"), "midi"),
        (banks_dir.into(), "samplers"),
    ] {
        for f in toml_files(&dir) {
            let name = f
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let entry = format!("{prefix}/{name}");
            if safe_backup_name(&entry) {
                entries.push((entry, f));
            }
        }
    }
    let manifest = Manifest {
        format: "cratedeck-backup".into(),
        version: 1,
        app_version: env!("CARGO_PKG_VERSION").into(),
        created_at: library::now_secs(),
        files: entries.iter().map(|(e, _)| e.clone()).collect(),
    };
    if let Some(dir) = zip_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let part = zip_path.with_extension("zip.part");
    let file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let result = (|| -> Result<(), String> {
        for (entry, path) in &entries {
            zip.start_file(entry.as_str(), opts)
                .map_err(|e| e.to_string())?;
            let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
            std::io::copy(&mut f, &mut zip).map_err(|e| e.to_string())?;
        }
        zip.start_file("manifest.json", opts)
            .map_err(|e| e.to_string())?;
        zip.write_all(
            serde_json::to_string_pretty(&manifest)
                .map_err(|e| e.to_string())?
                .as_bytes(),
        )
        .map_err(|e| e.to_string())?;
        zip.finish().map_err(|e| e.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            std::fs::rename(&part, zip_path).map_err(|e| e.to_string())?;
            Ok(manifest)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

/// Unpack a full backup into the empty folder `into` (names and sizes
/// checked). Returns the manifest.
pub fn unpack_full_backup(zip_path: &Path, into: &Path) -> Result<Manifest, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    if zip.len() > MAX_ENTRIES {
        return Err(tr("Zu viele Einträge in der Sicherung").into());
    }
    let mut manifest = None;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.to_string();
        if entry.is_dir() {
            continue;
        }
        if !safe_backup_name(&name) {
            return Err(tf!(
                "Unzulässiger Dateiname in der Sicherung: {name}",
                "Name not allowed in the backup: {name}"
            ));
        }
        let max = if name == "library.sqlite" {
            MAX_LIBRARY
        } else {
            MAX_SMALL
        };
        if entry.size() > max {
            return Err(tf!(
                "Datei zu groß in der Sicherung: {name}",
                "File too large in the backup: {name}"
            ));
        }
        let dest = name.split('/').fold(into.to_path_buf(), |p, c| p.join(c));
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let mut out = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
        // Never trust the size in the header alone (ZIP bombs).
        let copied =
            std::io::copy(&mut (&mut entry).take(max + 1), &mut out).map_err(|e| e.to_string())?;
        drop(out);
        if copied > max {
            return Err(tf!(
                "Datei zu groß in der Sicherung: {name}",
                "File too large in the backup: {name}"
            ));
        }
        if name == "manifest.json" {
            let mut text = String::new();
            std::fs::File::open(&dest)
                .and_then(|mut f| f.read_to_string(&mut text))
                .map_err(|e| e.to_string())?;
            let m: Manifest = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            manifest = Some(m);
        }
    }
    let m = manifest
        .ok_or_else(|| tr("Keine manifest.json – keine CrateDeck-Sicherung").to_string())?;
    if m.format != "cratedeck-backup" || !into.join("library.sqlite").is_file() {
        return Err(tr("Keine CrateDeck-Sicherung").into());
    }
    Ok(m)
}

/// Copy the settings files of an unpacked backup into place.
fn install_settings(from: &Path, config_dir: &Path, banks_dir: &Path) -> Result<usize, String> {
    let mut n = 0;
    if from.join("config.toml").is_file() {
        std::fs::create_dir_all(config_dir).map_err(|e| e.to_string())?;
        std::fs::copy(from.join("config.toml"), config_dir.join("config.toml"))
            .map_err(|e| e.to_string())?;
        n += 1;
    }
    for (sub, dest) in [
        ("midi", config_dir.join("midi")),
        ("samplers", banks_dir.into()),
    ] {
        let files = toml_files(&from.join(sub));
        if files.is_empty() {
            continue;
        }
        std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
        for f in files {
            if let Some(name) = f.file_name() {
                std::fs::copy(&f, dest.join(name)).map_err(|e| e.to_string())?;
                n += 1;
            }
        }
    }
    Ok(n)
}

fn stamp() -> String {
    library::backup::stamp_of(library::now_secs())
}

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

impl CrateDeckApp {
    /// After the library is open: notices, a short report of a takeover,
    /// today's backup.
    pub fn after_library_open(&mut self) {
        if let Some(n) = self.library.notice().cloned() {
            let log = config::data_dir().join("cratedeck.log");
            let msg = match n {
                StorageNotice::TakeoverFailed(e) => tf!(
                    "Bibliothek konnte nicht nach SQLite übernommen werden ({e}) – CrateDeck arbeitet mit der alten Datei weiter und versucht es beim nächsten Start erneut. Log: {}",
                    "The library could not be moved to SQLite ({e}) – CrateDeck keeps using the old file and tries again at the next start. Log: {}",
                    log.display()
                ),
                StorageNotice::NewerSchema(v) => tf!(
                    "Die Bibliothek stammt von einer neueren CrateDeck-Version (Schema {v}) – sie wird nur gelesen, Änderungen werden nicht gespeichert.",
                    "The library comes from a newer CrateDeck (schema {v}) – it is only read, changes are not saved."
                ),
            };
            self.set_status(msg, true);
            return;
        }
        if let Some(r) = self.library.takeover_report().cloned() {
            let extra = if r.unreadable + r.dangling_list_items > 0 {
                tf!(
                    " – {} unlesbare Einträge aufgehoben (Tabelle „unreadable“)",
                    " – {} unreadable entries kept (table “unreadable”)",
                    r.unreadable + r.dangling_list_items
                )
            } else {
                String::new()
            };
            self.set_status(
                tf!(
                    "Bibliothek übernommen: {} Tracks, {} Listen, {} Verlaufseinträge{extra}",
                    "Library moved to SQLite: {} tracks, {} lists, {} history entries{extra}",
                    r.counts.tracks,
                    r.counts.lists,
                    r.counts.history
                ),
                r.unreadable + r.dangling_list_items > 0,
            );
        }
        if self.library.storage_path().is_some() {
            match library::backup::daily_backup(&self.library, &backups_dir(), library::now_secs())
            {
                Ok(Some(p)) => tracing::info!("Bibliothek gesichert: {}", p.display()),
                Ok(None) => {}
                Err(e) => tracing::warn!("Tägliche Sicherung fehlgeschlagen: {e}"),
            }
        }
    }

    /// Per frame: the background opening, write errors, finished jobs.
    pub fn library_io_tick(&mut self) {
        if let Some(op) = &self.lib_io.opening {
            match op.rx.try_recv() {
                Ok(Ok(mut lib)) => {
                    self.lib_io.opening = None;
                    crate::migrate::fix_library(&mut lib);
                    self.library = lib;
                    self.automix.queue = self.library.setting("automix_queue").unwrap_or_default();
                    self.after_library_open();
                }
                Ok(Err(e)) => {
                    self.lib_io.opening = None;
                    tracing::error!("Bibliothek konnte nicht geöffnet werden: {e}");
                    self.set_status(
                        tf!(
                            "Bibliothek nicht verfügbar: {e}",
                            "Library not available: {e}"
                        ),
                        true,
                    );
                }
                Err(_) => {}
            }
        }
        if let Some(e) = self.library.take_write_error() {
            self.set_status(
                tf!(
                    "Bibliothek: Speichern fehlgeschlagen ({e})",
                    "Library: saving failed ({e})"
                ),
                true,
            );
        }
        if let Some(rx) = &self.lib_io.job {
            if let Ok(r) = rx.try_recv() {
                self.lib_io.job = None;
                match r {
                    Ok(m) => self.set_status(m, false),
                    Err(e) => self.set_status(e, true),
                }
            }
        }
    }

    /// Is the library still being taken over (and for how long)?
    pub fn library_opening(&self) -> Option<(f32, f32)> {
        self.lib_io
            .opening
            .as_ref()
            .map(|o| (o.progress(), o.started.elapsed().as_secs_f32()))
    }

    /// Restore a library backup (after confirmation).
    pub fn restore_library_backup(&mut self, backup: &Path) {
        match self.library.restore_backup(backup, &backups_dir()) {
            Ok(safety) => {
                self.automix.queue = self.library.setting("automix_queue").unwrap_or_default();
                self.set_status(
                    tf!(
                        "Sicherung wiederhergestellt ({} Tracks) – der vorige Stand liegt in {}",
                        "Backup restored ({} tracks) – the previous state is in {}",
                        self.library.len(),
                        safety.display()
                    ),
                    false,
                );
            }
            Err(e) => self.set_status(
                tf!(
                    "Wiederherstellen fehlgeschlagen: {e}",
                    "Restore failed: {e}"
                ),
                true,
            ),
        }
    }

    /// Datei → "CrateDeck sichern …": ZIP with library and settings.
    pub fn full_backup_dialog(&mut self) {
        let Some(zip) = rfd::FileDialog::new()
            .add_filter("ZIP", &["zip"])
            .set_file_name(format!("CrateDeck-{}.zip", stamp()))
            .save_file()
        else {
            return;
        };
        if !self.demo_mode {
            self.cfg.save();
            self.save_mapping();
        }
        self.start_full_backup(zip);
    }

    fn start_full_backup(&mut self, zip: PathBuf) {
        let copy = std::env::temp_dir().join(format!("cratedeck-backup-{}.sqlite", stamp()));
        let done = self.library.backup_async(&copy);
        let (tx, rx) = channel();
        let config_dir = config::config_dir();
        let banks = crate::sampler::Bank::dir();
        std::thread::spawn(move || {
            let r = done
                .recv()
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()))
                .and_then(|()| write_full_backup(&copy, &config_dir, &banks, &zip))
                .map(|m| {
                    tf!(
                        "CrateDeck gesichert: {} ({} Dateien)",
                        "CrateDeck backed up: {} ({} files)",
                        zip.display(),
                        m.files.len() + 1
                    )
                });
            let _ = std::fs::remove_file(&copy);
            let _ = tx.send(r);
        });
        self.lib_io.job = Some(rx);
    }

    /// Restore a full backup (after confirmation): the current state is
    /// backed up first, then library, settings, MIDI mappings and sampler
    /// banks are replaced.
    pub fn restore_full_backup(&mut self, zip: &Path) {
        let r = (|| -> Result<String, String> {
            let work = config::data_dir().join(format!("restore-{}", stamp()));
            let _ = std::fs::remove_dir_all(&work);
            std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
            let manifest = unpack_full_backup(zip, &work);
            let manifest = match manifest {
                Ok(m) => m,
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&work);
                    return Err(e);
                }
            };
            // The current state first (library copy + settings).
            let before = backups_dir().join(format!("cratedeck-before-restore-{}.zip", stamp()));
            let copy = work.join("current.sqlite");
            self.library.backup_to(&copy).map_err(|e| e.to_string())?;
            write_full_backup(
                &copy,
                &config::config_dir(),
                &crate::sampler::Bank::dir(),
                &before,
            )?;
            self.library
                .restore_backup(&work.join("library.sqlite"), &backups_dir())
                .map_err(|e| e.to_string())?;
            let n = install_settings(&work, &config::config_dir(), &crate::sampler::Bank::dir())?;
            let _ = std::fs::remove_dir_all(&work);
            // Settings take effect at once where possible.
            self.cfg = config::AppConfig::load();
            self.automix.queue = self.library.setting("automix_queue").unwrap_or_default();
            Ok(tf!(
                "Sicherung vom {} eingespielt: {} Tracks, {} Einstellungsdateien. Bitte CrateDeck neu starten, damit alle Einstellungen gelten. Der vorige Stand liegt in {}",
                "Backup of {} restored: {} tracks, {} settings files. Please restart CrateDeck so every setting applies. The previous state is in {}",
                library::backup::date_of(manifest.created_at),
                self.library.len(),
                n,
                before.display()
            ))
        })();
        match r {
            Ok(m) => self.set_status(m, false),
            Err(e) => self.set_status(
                tf!(
                    "Sicherung einspielen fehlgeschlagen: {e}",
                    "Restoring the backup failed: {e}"
                ),
                true,
            ),
        }
    }

    /// The export of the export window.
    pub fn export_library(&mut self) {
        let json = self.lib_io.export_json;
        let scope = if self.lib_io.export_view {
            match self.browser.source {
                library::Source::List(id) if self.browser.query.trim().is_empty() => {
                    library::export::Scope::list(&self.library, id)
                }
                _ => library::export::Scope::tracks(self.browser.view.clone()),
            }
        } else {
            library::export::Scope::default()
        };
        let ext = if json { "json" } else { "csv" };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(if json { "JSON" } else { "CSV" }, &[ext])
            .set_file_name(format!("CrateDeck-Bibliothek-{}.{ext}", stamp()))
            .save_file()
        else {
            return;
        };
        // Built here (needs the library), serialised and written on a thread.
        let (tx, rx) = channel();
        if json {
            let file = library::export::build(&self.library, &scope);
            let n = file.tracks.len();
            std::thread::spawn(move || {
                let r = serde_json::to_vec_pretty(&file)
                    .map_err(|e| e.to_string())
                    .and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string()))
                    .map(|()| {
                        tf!(
                            "{n} Tracks exportiert: {}",
                            "{n} tracks exported: {}",
                            path.display()
                        )
                    });
                let _ = tx.send(r);
            });
        } else {
            let text = library::export::to_csv(&self.library, &scope);
            let n = text.lines().count().saturating_sub(1);
            std::thread::spawn(move || {
                let r = std::fs::write(&path, text)
                    .map_err(|e| e.to_string())
                    .map(|()| {
                        tf!(
                            "{n} Tracks exportiert: {}",
                            "{n} tracks exported: {}",
                            path.display()
                        )
                    });
                let _ = tx.send(r);
            });
        }
        self.lib_io.job = Some(rx);
        self.lib_io.export_open = false;
    }
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

/// Progress of a takeover, export window and confirmations.
pub fn windows(app: &mut CrateDeckApp, ctx: &eframe::egui::Context) {
    use eframe::egui;
    if let Some((p, secs)) = app.library_opening() {
        if secs > 1.0 {
            egui::Window::new(tr("Bibliothek wird übernommen"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(tr(
                        "Die Bibliothek wird einmalig in das neue Format (SQLite) übernommen. Die alte Datei bleibt als library.redb.bak erhalten.",
                    ));
                    ui.add(egui::ProgressBar::new(p).show_percentage());
                });
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if app.lib_io.export_open {
        let mut open = true;
        egui::Window::new(tr("Bibliothek exportieren"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.radio_value(
                    &mut app.lib_io.export_json,
                    true,
                    tr("JSON – alles: Tracks mit allen Feldern, Cues, Grid-Marker, Mix-Punkte, Playlists, Crates, Verlauf"),
                );
                ui.radio_value(
                    &mut app.lib_io.export_json,
                    false,
                    tr("CSV – nur die Track-Spalten (Tabellenkalkulation)"),
                );
                ui.separator();
                ui.radio_value(&mut app.lib_io.export_view, false, tr("Ganze Bibliothek"));
                ui.radio_value(
                    &mut app.lib_io.export_view,
                    true,
                    tf!(
                        "Nur die aktuelle Ansicht ({} Tracks: Playlist, Crate oder Suchergebnis)",
                        "Current view only ({} tracks: playlist, crate or search result)",
                        app.browser.view.len()
                    ),
                );
                ui.label(
                    egui::RichText::new(tr(
                        "Pfade werden absolut und relativ zum Musikordner gespeichert – das Format ist in docs/export-format.md beschrieben.",
                    ))
                    .size(11.0)
                    .color(crate::ui::theme::TEXT_DIM),
                );
                if ui.button(tr("Exportieren …")).clicked() {
                    app.export_library();
                }
            });
        if !open {
            app.lib_io.export_open = false;
        }
    }
    let mut decision: Option<(bool, bool)> = None;
    for (full, file) in [
        (false, app.lib_io.confirm_restore.clone()),
        (true, app.lib_io.confirm_full_restore.clone()),
    ] {
        let Some(file) = file else { continue };
        egui::Window::new(if full {
            tr("Sicherung einspielen?")
        } else {
            tr("Sicherung wiederherstellen?")
        })
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(file.display().to_string());
            ui.label(if full {
                tr("Bibliothek, Einstellungen, MIDI-Mappings und Sampler-Banken werden durch die Sicherung ersetzt. Der aktuelle Stand wird vorher selbst gesichert.")
            } else {
                tr("Die Bibliothek wird durch diese Sicherung ersetzt. Der aktuelle Stand wird vorher selbst gesichert.")
            });
            ui.horizontal(|ui| {
                if ui.button(tr("Ersetzen")).clicked() {
                    decision = Some((full, true));
                }
                if ui.button(tr("Abbrechen")).clicked() {
                    decision = Some((full, false));
                }
            });
        });
    }
    match decision {
        Some((false, go)) => {
            if let Some(f) = app.lib_io.confirm_restore.take().filter(|_| go) {
                app.restore_library_backup(&f);
            }
        }
        Some((true, go)) => {
            if let Some(f) = app.lib_io.confirm_full_restore.take().filter(|_| go) {
                app.restore_full_backup(&f);
            }
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cratedeck_full_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names_in_a_backup_are_checked() {
        for ok in [
            "library.sqlite",
            "config.toml",
            "midi/mapping.toml",
            "samplers/Default.toml",
        ] {
            assert!(safe_backup_name(ok), "{ok}");
        }
        for bad in [
            "../config.toml",
            "/etc/passwd",
            "C:config.toml",
            "midi/../x.toml",
            "samplers/a.wav",
            "other/x.toml",
            "midi/sub/x.toml",
            "a\\b.toml",
            "",
        ] {
            assert!(!safe_backup_name(bad), "{bad}");
        }
    }

    #[test]
    fn full_backup_round_trip_and_bad_zip() {
        let d = tmp("round");
        let cfg = d.join("config");
        let banks = d.join("samplers");
        std::fs::create_dir_all(cfg.join("midi")).unwrap();
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::write(cfg.join("config.toml"), "ui_zoom = 1.25\n").unwrap();
        std::fs::write(cfg.join("midi").join("mapping.toml"), "name = \"X\"\n").unwrap();
        std::fs::write(banks.join("Default.toml"), "name = \"Default\"\n").unwrap();
        std::fs::write(banks.join("kick.wav"), b"RIFF").unwrap();
        let lib_dir = d.join("data");
        let mut lib = Library::open(&lib_dir.join("library.sqlite")).unwrap();
        lib.add_scanned(vec![library::Track {
            path: "/m/a.mp3".into(),
            title: "A".into(),
            ..Default::default()
        }])
        .unwrap();
        let copy = d.join("copy.sqlite");
        lib.backup_to(&copy).unwrap();
        let zip = d.join("out").join("backup.zip");
        let m = write_full_backup(&copy, &cfg, &banks, &zip).unwrap();
        assert_eq!(
            m.files,
            vec![
                "library.sqlite",
                "config.toml",
                "midi/mapping.toml",
                "samplers/Default.toml"
            ],
            "no audio files"
        );
        // Unpack and install somewhere else.
        let into = d.join("unpacked");
        std::fs::create_dir_all(&into).unwrap();
        assert_eq!(unpack_full_backup(&zip, &into).unwrap(), m);
        let (cfg2, banks2) = (d.join("config2"), d.join("samplers2"));
        assert_eq!(install_settings(&into, &cfg2, &banks2).unwrap(), 3);
        assert_eq!(
            std::fs::read_to_string(cfg2.join("midi").join("mapping.toml")).unwrap(),
            "name = \"X\"\n"
        );
        assert!(!banks2.join("kick.wav").exists());
        // The library in it is complete; restoring it brings it back.
        lib.add_scanned(vec![library::Track {
            path: "/m/b.mp3".into(),
            title: "B".into(),
            ..Default::default()
        }])
        .unwrap();
        lib.restore_backup(&into.join("library.sqlite"), &d.join("backups"))
            .unwrap();
        assert_eq!(lib.len(), 1);
        // A ZIP with a path outside is refused.
        let evil = d.join("evil.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&evil).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("../escape.toml", o).unwrap();
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
        }
        let into2 = d.join("unpacked2");
        std::fs::create_dir_all(&into2).unwrap();
        assert!(unpack_full_backup(&evil, &into2).is_err());
        assert!(!d.join("escape.toml").exists());
        drop(lib);
        let _ = std::fs::remove_dir_all(&d);
    }
}
