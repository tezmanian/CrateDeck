//! The delay in the top bar (all network outputs) and the AirPlay password
//! dialog. The list itself is in `netspk_ui`.

use eframe::egui::{self, RichText};

use super::theme;

use crate::app::CrateDeckApp;
use crate::i18n::tr;

/// The delay shown next to the audio output in the top bar.
pub fn top_bar_label(app: &CrateDeckApp, ui: &mut egui::Ui) {
    if let Some(s) = app.network_summary() {
        ui.label(RichText::new(s).size(11.5).color(theme::CUE))
            .on_hover_text(tr(
                "Die Lautsprecher spielen später als der Kopfhörer (Netzwerk-Verzögerung)",
            ));
    }
}

/// Ask for the password of a speaker that needs one.
pub fn password_dialog(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some((id, mut typed)) = app.airplay.ask.take() else {
        return;
    };
    let name = app
        .airplay
        .devices
        .iter()
        .find(|d| d.id == id)
        .map(|d| d.name.clone())
        .unwrap_or_else(|| id.clone());
    let mut open = true;
    let mut go = false;
    egui::Window::new(tf!("Passwort für „{name}“", "Password for “{name}”"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut typed).password(true));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            ui.horizontal(|ui| {
                if ui.button(tr("Verbinden")).clicked() {
                    go = true;
                }
                if ui.button(tr("Abbrechen")).clicked() {
                    open = false;
                }
            });
        });
    if go && !typed.is_empty() {
        app.set_airplay_password(&id, &typed);
    } else if open {
        app.airplay.ask = Some((id, typed));
    } else {
        // Not now: do not ask again for this speaker until it is re-chosen.
        app.cfg.airplay.selected.retain(|x| x != &id);
    }
}
