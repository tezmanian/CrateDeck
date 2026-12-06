//! Settings section for AI stem models: download from Hugging Face,
//! select, delete.

use crate::i18n::tr;
use std::sync::atomic::Ordering;

use eframe::egui::{self, RichText};

use super::theme;
use crate::ai_stems::{self, MODELS};
use crate::app::CrateDeckApp;

/// Draw the AI model section.
pub fn ai_model_settings(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.label(RichText::new(tr("KI-Stem-Trennung (Demucs, ONNX Runtime)")).strong());
    ui.label(
        RichText::new(tf!(
            "Modelle werden von Hugging Face geladen und in {} gespeichert (nicht im Projekt). \
             Vorberechnete Stems nutzen das gewählte Modell; ohne Modell wird das DSP-Verfahren \
             verwendet.",
            "Models are downloaded from Hugging Face and stored in {} (not in the project). \
             Precomputed stems use the selected model; without a model the DSP method is used.",
            ai_stems::models_dir().display()
        ))
        .color(theme::TEXT_DIM),
    );
    let mut selected = app.cfg.stem_model.clone();
    ui.radio_value(&mut selected, None, tr("DSP (ohne KI, sofort)"));
    for m in MODELS.iter() {
        ui.vertical(|ui| {
            let installed = ai_stems::is_installed(m);
            let label = format!("{} – {}", m.name, tr(m.description));
            ui.add_enabled_ui(installed, |ui| {
                ui.radio_value(&mut selected, Some(m.id.to_string()), label);
            });
            ui.horizontal(|ui| {
                let size = format!("{:.0} MB", m.size as f64 / 1e6);
                if let Some(dl) = app.model_downloads.get(m.id).cloned() {
                    let done = dl.done.load(Ordering::Relaxed);
                    let total = dl.total.load(Ordering::Relaxed).max(1);
                    if dl.finished.load(Ordering::Relaxed) {
                        let err = dl.error.lock().ok().and_then(|e| e.clone());
                        app.model_downloads.remove(m.id);
                        match err {
                            Some(e) => app.set_status(format!("Download {}: {e}", m.name), true),
                            None => {
                                app.set_status(
                                    tf!("Modell {} bereit", "Model {} ready", m.name),
                                    false,
                                );
                                if selected.is_none() {
                                    selected = Some(m.id.to_string());
                                }
                            }
                        }
                    } else {
                        ui.add(
                            egui::ProgressBar::new(done as f32 / total as f32)
                                .desired_width(160.0)
                                .text(format!(
                                    "{:.0} / {:.0} MB",
                                    done as f64 / 1e6,
                                    total as f64 / 1e6
                                )),
                        );
                        if ui.small_button(tr("Abbrechen")).clicked() {
                            dl.cancel.store(true, Ordering::Relaxed);
                        }
                    }
                } else if installed {
                    ui.label(
                        RichText::new(tf!("✔ installiert ({size})", "✔ installed ({size})"))
                            .color(theme::PLAY),
                    );
                    if ui.small_button(tr("Löschen")).clicked() {
                        ai_stems::remove(m);
                        if selected.as_deref() == Some(m.id) {
                            selected = None;
                        }
                    }
                } else if ui
                    .button(tf!("Herunterladen ({size})", "Download ({size})"))
                    .on_hover_text(ai_stems::url(m))
                    .clicked()
                {
                    let st = ai_stems::start_download(m, ui.ctx().clone());
                    app.model_downloads.insert(m.id, st);
                }
            });
        });
    }
    if selected != app.cfg.stem_model {
        app.cfg.stem_model = selected;
        if !app.demo_mode {
            app.cfg.save();
        }
    }
    ui.add_enabled_ui(app.stem_model().is_some(), |ui| {
        ui.checkbox(
            &mut app.cfg.stem_model_live,
            tr("KI auch beim Laden nutzen, wenn noch keine Stems gespeichert sind (dauert länger)"),
        );
    });
    ui.label(
        RichText::new(tr(
            "Tipp: Tracks in der Bibliothek per Rechtsklick → „Stems vorberechnen“ vorab mit KI \
             berechnen; beim Laden sind die Stems dann sofort da.",
        ))
        .color(theme::TEXT_DIM),
    );
    if !app.model_downloads.is_empty() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
    ui.separator();
}
