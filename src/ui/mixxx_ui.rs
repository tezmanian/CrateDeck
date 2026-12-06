//! Settings → MIDI: import a Mixxx mapping (with the coverage report first)
//! and export the active mapping as a Mixxx mapping (with the list of what
//! gets lost and the licence note first).

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use midi::mixxx::{self, Coverage, Imported};
use midi::Mapping;

use super::theme;
use crate::app::CrateDeckApp;
use crate::config;
use crate::i18n::{is_en, tr};

/// Import waiting for the user's decision.
pub struct Review {
    imported: Imported,
    xml_path: PathBuf,
    /// Trial run of the scripts (init and every script function once).
    probe: Option<mixxx_script::probe::ProbeResult>,
}

/// Export waiting for the user's decision.
pub struct ExportAsk {
    mapping: Mapping,
    losses: Vec<String>,
}

/// State of import and export.
#[derive(Default)]
pub struct MixxxState {
    review: Option<Review>,
    export: Option<ExportAsk>,
}

/// Folder of the imported Mixxx mappings.
pub fn import_dir() -> PathBuf {
    config::config_dir().join("midi").join("mixxx")
}

/// File-name safe version of a name.
fn safe(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "mapping".into()
    } else {
        s
    }
}

/// The mappings imported from Mixxx (lowest priority when a device is
/// recognised: own mappings, then the bundled ones, then these).
pub fn imported_mappings() -> Vec<(String, Mapping)> {
    let Ok(rd) = std::fs::read_dir(import_dir()) else {
        return Vec::new();
    };
    let mut v: Vec<(String, Mapping)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path().join("mapping.toml");
            let mut m = Mapping::load(&p).ok()?;
            m.base_dir = Some(e.path());
            Some((format!("mixxx-{}.toml", e.file_name().to_string_lossy()), m))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// Read a `*.midi.xml` and prepare the report.
fn load(path: &Path) -> Result<Review, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let preset = mixxx::parse_xml(&text).map_err(|e| e.to_string())?;
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    // The scripts run sandboxed with time and memory limits; a broken one
    // only ends up in the report.
    let probe = if preset.scripts.is_empty() {
        None
    } else {
        mixxx_script::probe::probe(&text, move |n| std::fs::read_to_string(dir.join(n)).ok()).ok()
    };
    let mut imported = mixxx::import(&preset);
    if let Some(p) = &probe {
        let err = p.init_error.clone().or_else(|| {
            p.handlers_failed
                .first()
                .map(|h| format!("{}: {}", h.0, h.1))
        });
        // The script layer is connected: entries by script count when the
        // trial run passed and every control they use is known.
        imported
            .coverage
            .apply_probe(p.passed(), err, &p.missing_controls);
    }
    Ok(Review {
        imported,
        xml_path: path.to_path_buf(),
        probe,
    })
}

/// Copy the XML and the script files next to it into the import folder and
/// write the translated mapping. Scripts are kept for the script layer.
fn accept(r: &Review) -> Result<PathBuf, String> {
    let dir = import_dir().join(safe(&r.imported.mapping.name));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let src_dir = r.xml_path.parent().unwrap_or(Path::new("."));
    if let Some(name) = r.xml_path.file_name() {
        std::fs::copy(&r.xml_path, dir.join(name)).map_err(|e| e.to_string())?;
    }
    if let Ok(text) = std::fs::read_to_string(&r.xml_path) {
        if let Ok(p) = mixxx::parse_xml(&text) {
            for f in p.scripts {
                let from = src_dir.join(&f.filename);
                if from.is_file() {
                    let to = dir.join(&f.filename);
                    if let Some(parent) = to.parent() {
                        std::fs::create_dir_all(parent).ok();
                    }
                    std::fs::copy(&from, &to).ok();
                }
            }
        }
    }
    let mut mapping = r.imported.mapping.clone();
    // Mappings with scripts run them (own thread) when the controller connects.
    let has_scripts = std::fs::read_to_string(&r.xml_path)
        .ok()
        .and_then(|t| mixxx::parse_xml(&t).ok())
        .is_some_and(|p| !p.scripts.is_empty());
    if has_scripts {
        mapping.mixxx_xml = r
            .xml_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
    }
    mapping
        .save(&dir.join("mapping.toml"))
        .map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Buttons in the MIDI tab.
pub fn buttons(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(tr("Mixxx-Mapping importieren …"))
            .on_hover_text(tr(
                "Liest eine .midi.xml aus Mixxx und zeigt vor dem Übernehmen, was davon in CrateDeck funktioniert",
            ))
            .clicked()
        {
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("Mixxx", &["xml"])
                .pick_file()
            {
                match load(&p) {
                    Ok(r) => app.midi.mixxx.review = Some(r),
                    Err(e) => app.set_status(format!("Mixxx: {e}"), true),
                }
            }
        }
        if ui
            .button(tr("Als Mixxx-Mapping exportieren …"))
            .on_hover_text(tr("Schreibt das aktive Mapping als Mixxx-XML (GPL-2.0-or-later)"))
            .clicked()
        {
            let m = app
                .midi
                .mapping
                .lock()
                .map(|m| m.clone())
                .unwrap_or_default();
            app.midi.mixxx.export = Some(ExportAsk {
                losses: mixxx::export_losses(&m),
                mapping: m,
            });
        }
    });
}

fn coverage_text(c: &Coverage) -> String {
    c.summary(is_en())
}

/// The review and export windows.
pub fn windows(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let mut accepted = None;
    let mut close_review = false;
    if let Some(r) = &app.midi.mixxx.review {
        egui::Window::new(tr("Mixxx-Mapping importieren"))
            .collapsible(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let m = &r.imported.mapping;
                ui.label(RichText::new(&m.name).strong());
                ui.label(
                    RichText::new(tr("Community (Mixxx), ungetestet"))
                        .color(theme::CUE),
                );
                ui.label(RichText::new(&m.source).size(11.0).color(theme::TEXT_DIM));
                ui.separator();
                ui.label(coverage_text(&r.imported.coverage));
                if let Some(p) = &r.probe {
                    let text = match (&p.init_error, p.handlers_failed.first()) {
                        (None, None) => tf!(
                            "Probelauf der Skripte: bestanden ({} Funktionen)",
                            "Trial run of the scripts: passed ({} functions)",
                            p.handlers_ok
                        ),
                        (Some(e), _) => tf!(
                            "Probelauf der Skripte: fehlgeschlagen – {e}",
                            "Trial run of the scripts: failed – {e}"
                        ),
                        (None, Some((f, e))) => tf!(
                            "Probelauf der Skripte: {} Funktionen fehlerhaft, z. B. {f}: {e}",
                            "Trial run of the scripts: {} functions failed, e.g. {f}: {e}",
                            p.handlers_failed.len()
                        ),
                    };
                    ui.label(RichText::new(text).size(11.0).color(theme::TEXT_DIM));
                }
                if r.imported.coverage.script > 0 {
                    ui.label(
                        RichText::new(tr(
                            "Zuordnungen mit Skript (Jog, Shift, LEDs …) laufen erst mit der Skript-Schicht von CrateDeck; sie sind hier noch nicht aktiv.",
                        ))
                        .size(11.0)
                        .color(theme::TEXT_DIM),
                    );
                }
                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    for x in &r.imported.coverage.missing {
                        ui.label(
                            RichText::new(format!("{} – {}", x.what, x.reason))
                                .size(11.0)
                                .color(theme::TEXT_DIM),
                        );
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button(tr("Übernehmen")).clicked() {
                        accepted = Some(accept(r));
                        close_review = true;
                    }
                    if ui.button(tr("Abbrechen")).clicked() {
                        close_review = true;
                    }
                });
            });
    }
    if close_review {
        app.midi.mixxx.review = None;
    }
    match accepted {
        Some(Ok(dir)) => app.set_status(
            tf!(
                "Mixxx-Mapping übernommen: {}",
                "Mixxx mapping imported: {}",
                dir.display()
            ),
            false,
        ),
        Some(Err(e)) => app.set_status(format!("Mixxx: {e}"), true),
        None => {}
    }

    let mut done = false;
    let mut write: Option<Mapping> = None;
    if let Some(x) = &app.midi.mixxx.export {
        egui::Window::new(tr("Als Mixxx-Mapping exportieren"))
            .collapsible(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                if x.losses.is_empty() {
                    ui.label(tr("Alles aus diesem Mapping hat in Mixxx ein Gegenstück."));
                } else {
                    ui.label(tr("Das hat in Mixxx kein Gegenstück und fällt weg:"));
                    egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                        for l in &x.losses {
                            ui.label(RichText::new(l).size(11.0).color(theme::TEXT_DIM));
                        }
                    });
                }
                ui.label(
                    RichText::new(tr(
                        "Mit dem Export stimmst du zu, dass die Datei unter GPL-2.0-or-later steht (so kann sie bei Mixxx eingereicht werden).",
                    ))
                    .size(11.0)
                    .color(theme::CUE),
                );
                ui.horizontal(|ui| {
                    if ui.button(tr("Exportieren …")).clicked() {
                        write = Some(x.mapping.clone());
                        done = true;
                    }
                    if ui.button(tr("Abbrechen")).clicked() {
                        done = true;
                    }
                });
            });
    }
    if done {
        app.midi.mixxx.export = None;
    }
    if let Some(m) = write {
        if let Some(p) = rfd::FileDialog::new()
            .set_file_name(format!("{}.midi.xml", safe(&m.name)))
            .save_file()
        {
            match std::fs::write(&p, mixxx::export_xml(&m)) {
                Ok(()) => app.set_status(
                    tf!(
                        "Mixxx-Mapping geschrieben: {}",
                        "Mixxx mapping written: {}",
                        p.display()
                    ),
                    false,
                ),
                Err(e) => app.set_status(format!("Mixxx: {e}"), true),
            }
        }
    }
}
