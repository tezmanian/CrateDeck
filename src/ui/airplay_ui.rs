//! Settings → Audio → AirPlay, the delay in the top bar, the password
//! dialog.

use airplay::{DeviceState, Support};
use eframe::egui::{self, RichText};

use super::theme;
use crate::airplay_app::{state_text, support_text, Mode};
use crate::app::CrateDeckApp;
use crate::i18n::tr;

/// The AirPlay section of the audio tab.
pub fn section(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(RichText::new("AirPlay").strong());
    ui.label(
        RichText::new(tr(
            "CrateDeck sendet den Master selbst an AirPlay-1-Lautsprecher (auch mehrere). Gedacht für Automix und Partys: AirPlay verzögert um etwa 2 s, der Kopfhörer bleibt unverzögert.",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    if app.airplay.devices.is_empty() {
        ui.label(
            RichText::new(tr(
                "Suche Lautsprecher im Netzwerk … (Firewall: mDNS und UDP müssen erlaubt sein)",
            ))
            .color(theme::TEXT_DIM),
        );
    }
    let status = app
        .airplay
        .output
        .as_ref()
        .map(|o| o.status())
        .unwrap_or_default();
    let devices = app.airplay.devices.clone();
    // Chosen speakers that are not found right now stay in the list.
    let mut rows: Vec<(String, String, Option<airplay::DeviceInfo>)> = devices
        .iter()
        .map(|d| (d.id.clone(), d.name.clone(), Some(d.clone())))
        .collect();
    for id in &app.cfg.airplay.selected {
        if !rows.iter().any(|r| &r.0 == id) {
            let name = app.cfg.airplay.names.get(id).cloned().unwrap_or(id.clone());
            rows.push((id.clone(), name, None));
        }
    }
    let mut changed = false;
    for (id, name, info) in rows {
        let usable = info.as_ref().is_none_or(|d| d.support() == Support::Yes);
        ui.horizontal(|ui| {
            let mut on = app.cfg.airplay.selected.contains(&id);
            if ui
                .add_enabled(usable, egui::Checkbox::new(&mut on, &name))
                .changed()
            {
                if on {
                    app.cfg.airplay.selected.push(id.clone());
                    app.cfg.airplay.names.insert(id.clone(), name.clone());
                } else {
                    app.cfg.airplay.selected.retain(|x| x != &id);
                }
                changed = true;
            }
            if let Some(d) = &info {
                if !d.model.is_empty() {
                    ui.label(RichText::new(&d.model).size(11.0).color(theme::TEXT_DIM));
                }
                if let Some(t) = support_text(d.support()) {
                    ui.label(RichText::new(t).color(theme::CUE));
                    return;
                }
            } else {
                ui.label(RichText::new(tr("nicht gefunden")).color(theme::TEXT_DIM));
            }
            if on {
                let st = status.iter().find(|s| s.id == id);
                if let Some(s) = st {
                    let col = match s.state {
                        DeviceState::Playing => theme::PLAY,
                        DeviceState::Failed(_) => theme::RED,
                        _ => theme::CUE,
                    };
                    ui.label(RichText::new(state_text(&s.state)).size(11.0).color(col));
                }
                let mut v = app.cfg.airplay.volumes.get(&id).copied().unwrap_or(0.5);
                if ui
                    .add(egui::Slider::new(&mut v, 0.0..=1.0).show_value(false))
                    .on_hover_text(tr("Lautstärke dieses Lautsprechers"))
                    .changed()
                {
                    app.cfg.airplay.volumes.insert(id.clone(), v);
                    app.airplay_refresh();
                }
                if info.as_ref().is_some_and(|d| d.password) {
                    let key = ui.id().with(("ap_pw", &id));
                    let mut typed: String = ui.data_mut(|d| d.get_temp(key).unwrap_or_default());
                    ui.add(
                        egui::TextEdit::singleline(&mut typed)
                            .password(true)
                            .hint_text(tr("Passwort"))
                            .desired_width(110.0),
                    );
                    if ui
                        .add_enabled(!typed.is_empty(), egui::Button::new(tr("Speichern")))
                        .clicked()
                    {
                        app.set_airplay_password(&id, &typed);
                        typed.clear();
                    }
                    ui.data_mut(|d| d.insert_temp(key, typed));
                }
            }
        });
    }
    if changed {
        app.airplay_refresh();
    }
    ui.horizontal(|ui| {
        ui.label(tr("Ausgabe:"));
        let mut mode = app.cfg.airplay.mode;
        ui.radio_value(&mut mode, Mode::Extra, tr("zusätzlich zur Soundkarte"));
        ui.radio_value(
            &mut mode,
            Mode::Only,
            tr("nur AirPlay (Soundkarte: nur Kopfhörer)"),
        );
        if mode != app.cfg.airplay.mode {
            app.cfg.airplay.mode = mode;
            app.airplay_refresh();
        }
    });
    ui.horizontal(|ui| {
        ui.label(tr("Ziel-Verzögerung:"));
        ui.add(
            egui::Slider::new(&mut app.cfg.airplay.latency_secs, 0.5..=5.0)
                .suffix(" s")
                .fixed_decimals(1),
        )
        .on_hover_text(tr(
            "Größer ist stabiler im WLAN; kleiner geht nur so weit, wie der Lautsprecher es zulässt",
        ));
    });
    if let Some(s) = app.airplay_summary() {
        ui.label(RichText::new(s).color(theme::TEXT_DIM));
    }
}

/// The delay shown next to the audio output in the top bar.
pub fn top_bar_label(app: &CrateDeckApp, ui: &mut egui::Ui) {
    if let Some(s) = app.airplay_summary() {
        ui.label(RichText::new(s).size(11.5).color(theme::CUE))
            .on_hover_text(tr(
                "Die Lautsprecher spielen später als der Kopfhörer (AirPlay-Verzögerung)",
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
