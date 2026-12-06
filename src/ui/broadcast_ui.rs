//! ON AIR button, Settings → Broadcast and the password dialog.

use eframe::egui::{self, vec2, RichText};

use super::{theme, widgets};
use crate::app::CrateDeckApp;
use crate::broadcast::encode::Format;
use crate::broadcast::profiles::{self, Profile};
use crate::broadcast::protocol::Server;
use crate::broadcast::sender::State;
use crate::broadcast_app::{reason_text, state_text};
use crate::i18n::tr;

/// The ON AIR button next to REC (right-click: choose the profile).
pub fn on_air_button(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let status = app.broadcast.running.as_ref().map(|b| (b.status(), b.kbps));
    let (label, color, active, hover) = match &status {
        None => (
            "ON AIR".to_string(),
            theme::RED,
            false,
            tr("Live senden (Rechtsklick: Server wählen)").to_string(),
        ),
        Some((s, kbps)) => {
            let (label, color) = match &s.state {
                State::OnAir(t) => (
                    format!(
                        "ON AIR {}",
                        widgets::format_duration(t.elapsed().as_secs_f64())
                    ),
                    theme::RED,
                ),
                State::Connecting => ("ON AIR …".to_string(), theme::CUE),
                State::Retrying { .. } => ("ON AIR ⚠".to_string(), theme::CUE),
                State::Failed(_) => ("ON AIR ✖".to_string(), theme::CUE),
                State::Stopped => ("ON AIR".to_string(), theme::RED),
            };
            let drops = s.dropped_frames as f64 / 48_000.0;
            let mut h = format!(
                "{} · {}\n{kbps} kbit/s · {}",
                app.broadcast.profile,
                state_text(&s.state),
                tf!("Aussetzer {drops:.1} s", "Dropouts {drops:.1} s")
            );
            if let State::Retrying { reason, .. } = &s.state {
                h.push('\n');
                h.push_str(&reason_text(reason));
            }
            if !app.broadcast_title().is_empty() {
                h.push('\n');
                h.push_str(app.broadcast_title());
            }
            (label, color, true, h)
        }
    };
    let r = widgets::dj_button(
        ui,
        &label,
        vec2(126.0, 24.0),
        widgets::ButtonStyle {
            color,
            active,
            text_size: 12.5,
        },
    )
    .on_hover_text(hover);
    if r.clicked() {
        if app.broadcast.running.is_some() {
            app.stop_broadcast();
        } else {
            app.start_broadcast();
        }
    }
    r.context_menu(|ui| {
        for (i, p) in app.cfg.broadcast.profiles.clone().iter().enumerate() {
            if ui.radio(app.cfg.broadcast.selected == i, &p.name).clicked() {
                app.cfg.broadcast.selected = i;
                ui.close_menu();
            }
        }
        if ui.button(tr("Server einrichten …")).clicked() {
            app.settings.open = true;
            app.settings.page = super::settings::Page::Streaming;
            app.settings.focus = Some("broadcast");
            ui.close_menu();
        }
    });
    // Status next to the button when something is wrong.
    if let Some((s, _)) = status {
        if matches!(s.state, State::Retrying { .. } | State::Failed(_)) {
            ui.label(
                RichText::new(state_text(&s.state))
                    .size(11.0)
                    .color(theme::CUE),
            );
        }
    }
}

/// Settings → Streaming: network speakers, live broadcast, the local stream
/// server, the network monitor.
pub fn streaming_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    super::netspk_ui::speakers_section(app, ui);
    ui.add_space(8.0);
    ui.separator();
    super::netspk_ui::heading(
        app,
        ui,
        tr("Live senden (Icecast / Shoutcast)"),
        "broadcast",
    );
    settings_tab(app, ui);
    ui.add_space(8.0);
    ui.separator();
    super::netspk_ui::server_section(app, ui);
    ui.add_space(8.0);
    ui.separator();
    super::netspk_ui::monitor_section(app, ui);
}

/// The live broadcast part of the Streaming tab.
fn settings_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    super::sandbox_ui::setting(app, ui);
    ui.separator();
    ui.label(RichText::new(tr("Server-Profile")).strong());
    let mut sel = app
        .cfg
        .broadcast
        .selected
        .min(app.cfg.broadcast.profiles.len().saturating_sub(1));
    ui.horizontal_wrapped(|ui| {
        for (i, p) in app.cfg.broadcast.profiles.iter().enumerate() {
            ui.selectable_value(&mut sel, i, &p.name);
        }
        if ui.button(tr("+ Neu")).clicked() {
            let mut p = Profile::default();
            let n = app.cfg.broadcast.profiles.len() + 1;
            p.name = format!("Server {n}");
            app.cfg.broadcast.profiles.push(p);
            sel = app.cfg.broadcast.profiles.len() - 1;
        }
    });
    app.cfg.broadcast.selected = sel;
    if app.cfg.broadcast.profiles.is_empty() {
        ui.label(RichText::new(tr("Noch keine Profile.")).color(theme::TEXT_DIM));
    } else {
        profile_editor(app, ui, sel);
    }
    ui.separator();
    ui.checkbox(
        &mut app.cfg.broadcast.also_record,
        tr("Beim Senden auch aufnehmen"),
    );
    ui.horizontal(|ui| {
        ui.label(tr("Titel-Format:"));
        ui.text_edit_singleline(&mut app.cfg.broadcast.title_pattern);
    });
    ui.label(
        RichText::new(tr(
            "{artist} und {title} werden ersetzt. Gesendet wird der Titel, der auf dem Master wirklich zu hören ist (10 s lang führt; Automix sofort).",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
}

fn profile_editor(app: &mut CrateDeckApp, ui: &mut egui::Ui, i: usize) {
    let old_name = app.cfg.broadcast.profiles[i].name.clone();
    let mut remove = false;
    {
        let p = &mut app.cfg.broadcast.profiles[i];
        egui::Grid::new("bc_grid")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(tr("Name"));
                ui.text_edit_singleline(&mut p.name);
                ui.end_row();
                ui.label(tr("Typ"));
                ui.horizontal(|ui| {
                    ui.radio_value(&mut p.server, Server::Icecast, "Icecast 2");
                    ui.radio_value(&mut p.server, Server::Shoutcast, "Shoutcast v1");
                });
                ui.end_row();
                ui.label(tr("Adresse"));
                ui.text_edit_singleline(&mut p.host);
                ui.end_row();
                ui.label(tr("Port"));
                ui.add(egui::DragValue::new(&mut p.port).range(1..=65_534));
                ui.end_row();
                if p.server == Server::Icecast {
                    ui.label("Mountpoint");
                    ui.text_edit_singleline(&mut p.mount);
                    ui.end_row();
                    ui.label(tr("Benutzer"));
                    ui.text_edit_singleline(&mut p.user);
                    ui.end_row();
                    ui.label("TLS");
                    ui.checkbox(&mut p.tls, tr("verschlüsselt (HTTPS)"));
                    ui.end_row();
                }
                ui.label("Format");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut p.format, Format::Opus, "Ogg Opus");
                    ui.radio_value(&mut p.format, Format::Mp3, "MP3");
                });
                ui.end_row();
                let (kbps, rate) = p.format.clamp(p.kbps, p.rate);
                (p.kbps, p.rate) = (kbps, rate);
                ui.label("Bitrate");
                egui::ComboBox::from_id_salt("bc_kbps")
                    .selected_text(format!("{} kbit/s", p.kbps))
                    .show_ui(ui, |ui| {
                        for k in p.format.bitrates() {
                            ui.selectable_value(&mut p.kbps, *k, format!("{k} kbit/s"));
                        }
                    });
                ui.end_row();
                ui.label(tr("Abtastrate"));
                egui::ComboBox::from_id_salt("bc_rate")
                    .selected_text(format!("{} Hz", p.rate))
                    .show_ui(ui, |ui| {
                        for r in p.format.sample_rates() {
                            ui.selectable_value(&mut p.rate, *r, format!("{r} Hz"));
                        }
                    });
                ui.end_row();
                ui.label(tr("Stream-Name"));
                ui.text_edit_singleline(&mut p.stream_name);
                ui.end_row();
                ui.label(tr("Beschreibung"));
                ui.text_edit_singleline(&mut p.description);
                ui.end_row();
                ui.label("Genre");
                ui.text_edit_singleline(&mut p.genre);
                ui.end_row();
                ui.label("URL");
                ui.text_edit_singleline(&mut p.url);
                ui.end_row();
                ui.label(tr("Öffentlich"));
                ui.checkbox(&mut p.public, tr("in Verzeichnissen anzeigen"));
                ui.end_row();
            });
    }
    // The password lives under the profile name in the keyring.
    let name = app.cfg.broadcast.profiles[i].name.clone();
    if name != old_name {
        if let Some(pw) = app.broadcast_password(&old_name) {
            profiles::delete_password(&old_name);
            app.set_broadcast_password(&name, &pw);
        }
    }
    let id = ui.id().with(("bc_pw", &name));
    let mut typed: String = ui.data_mut(|d| d.get_temp(id).unwrap_or_default());
    ui.horizontal(|ui| {
        ui.label(tr("Passwort"));
        ui.add(egui::TextEdit::singleline(&mut typed).password(true));
        if ui
            .add_enabled(!typed.is_empty(), egui::Button::new(tr("Speichern")))
            .clicked()
        {
            app.set_broadcast_password(&name, &typed);
            typed.clear();
        }
        let known = app.broadcast_password(&name).is_some();
        ui.label(
            RichText::new(if known {
                tr("gespeichert")
            } else {
                tr("fehlt")
            })
            .color(theme::TEXT_DIM),
        );
    });
    ui.data_mut(|d| d.insert_temp(id, typed));
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                app.broadcast.test.is_none(),
                egui::Button::new(tr("Verbindung testen")),
            )
            .clicked()
        {
            app.test_broadcast(i);
        }
        if app.broadcast.test.is_some() {
            ui.spinner();
        }
        if let Some((text, err)) = &app.broadcast.test_result {
            ui.label(RichText::new(text).color(if *err { theme::RED } else { theme::PLAY }));
        }
        if ui.button(tr("Profil löschen")).clicked() {
            remove = true;
        }
    });
    if remove {
        profiles::delete_password(&name);
        app.cfg.broadcast.profiles.remove(i);
        app.cfg.broadcast.selected = 0;
    }
}

/// Ask for a missing password.
pub fn password_dialog(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some((profile, mut typed)) = app.broadcast.ask.take() else {
        return;
    };
    let mut open = true;
    let mut go = false;
    egui::Window::new(tf!("Passwort für „{profile}“", "Password for “{profile}”"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut typed).password(true));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            ui.horizontal(|ui| {
                if ui.button(tr("Senden")).clicked() {
                    go = true;
                }
                if ui.button(tr("Abbrechen")).clicked() {
                    open = false;
                }
            });
        });
    if go && !typed.is_empty() {
        app.set_broadcast_password(&profile, &typed);
        app.start_broadcast();
    } else if open {
        app.broadcast.ask = Some((profile, typed));
    }
}
