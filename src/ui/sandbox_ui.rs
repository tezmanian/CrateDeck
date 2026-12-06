//! Sandbox on screen: button, banner, frame around decks and mixer, and the
//! question what to keep.

use eframe::egui::{self, vec2, Color32, RichText, Stroke};

use super::{theme, widgets};
use crate::app::CrateDeckApp;
use crate::i18n::tr;
use crate::sandbox_app::KeepCues;

/// The sandbox colour (clearly not a deck colour).
pub const SANDBOX: Color32 = Color32::from_rgb(0xFF, 0x4F, 0xD8);

/// The SANDBOX button in the top bar.
pub fn button(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let on = app.sandbox_on();
    if widgets::dj_button(
        ui,
        "SANDBOX",
        vec2(92.0, 24.0),
        widgets::ButtonStyle {
            color: SANDBOX,
            active: on,
            text_size: 12.5,
        },
    )
    .on_hover_text(tr(
        "Im Kopfhörer frei ausprobieren – das Publikum hört den Mix unverändert weiter",
    ))
    .clicked()
    {
        app.toggle_sandbox();
    }
}

/// The banner over the top of the waveforms while the sandbox is on (an
/// overlay, so nothing moves or gets cut off).
pub fn banner(app: &mut CrateDeckApp, ctx: &egui::Context) {
    if !app.sandbox_on() {
        return;
    }
    egui::Area::new(egui::Id::new("sandbox_banner"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 36.0])
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(SANDBOX)
                .corner_radius(4)
                .inner_margin(egui::Margin::symmetric(24, 3))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("SANDBOX – nur im Kopfhörer"))
                                .strong()
                                .color(theme::BG),
                        )
                        .extend(),
                    );
                });
        });
}

/// A clear frame around decks and mixer.
pub fn frame(app: &CrateDeckApp, ui: &egui::Ui, rect: egui::Rect) {
    if app.sandbox_on() {
        ui.painter().rect_stroke(
            rect.expand2(vec2(5.0, 3.0)),
            6.0,
            Stroke::new(3.0_f32, SANDBOX),
            egui::StrokeKind::Inside,
        );
    }
}

/// "Keep the changes?" after leaving.
pub fn dialog(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some(changes) = app.sandbox.ask.clone() else {
        return;
    };
    let mut answer = None;
    egui::Window::new(tr("Änderungen an Cues behalten?"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(tr(
                "In der Sandbox gesetzte oder gelöschte Cues und Grid-Änderungen sind Daten der Bibliothek.",
            ));
            ui.horizontal(|ui| {
                if ui.button(tr("Behalten")).clicked() {
                    answer = Some(true);
                }
                if ui.button(tr("Verwerfen")).clicked() {
                    answer = Some(false);
                }
            });
            let mut remember = app.cfg.sandbox_keep != KeepCues::Ask;
            if ui
                .checkbox(&mut remember, tr("Antwort merken (Einstellungen → Streaming)"))
                .changed()
            {
                app.cfg.sandbox_keep = if remember {
                    KeepCues::Keep
                } else {
                    KeepCues::Ask
                };
            }
        });
    if let Some(keep) = answer {
        if app.cfg.sandbox_keep != KeepCues::Ask {
            app.cfg.sandbox_keep = if keep {
                KeepCues::Keep
            } else {
                KeepCues::Discard
            };
        }
        app.sandbox.ask = None;
        app.apply_sandbox_changes(changes, keep);
    }
}

/// Setting: what happens with cue changes.
pub fn setting(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(RichText::new("Sandbox").strong());
    ui.horizontal(|ui| {
        ui.label(tr("Cue-Änderungen beim Verlassen:"));
        ui.radio_value(&mut app.cfg.sandbox_keep, KeepCues::Ask, tr("nachfragen"));
        ui.radio_value(&mut app.cfg.sandbox_keep, KeepCues::Keep, tr("behalten"));
        ui.radio_value(
            &mut app.cfg.sandbox_keep,
            KeepCues::Discard,
            tr("verwerfen"),
        );
    });
}
