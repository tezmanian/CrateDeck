//! Settings → Audio → Network speakers: AirPlay, Sonos and DLNA speakers in
//! one list, the network monitor (what the devices announce).

use airplay::DeviceState;
use eframe::egui::{self, RichText};

use super::theme;
use crate::airplay_app::{state_text, Mode};
use crate::app::CrateDeckApp;
use crate::i18n::tr;
use crate::netspeakers::{merge, Route, Row};
use crate::upnp_app::status_text;

/// The section of the audio tab.
pub fn section(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(RichText::new(tr("Netzwerk-Lautsprecher")).strong());
    ui.label(
        RichText::new(tr(
            "CrateDeck spielt den Master auf Lautsprecher im Netzwerk: AirPlay-1-Lautsprecher (Verzögerung etwa 2 s) \
             und Sonos sowie andere DLNA-/UPnP-Geräte (CrateDeck stellt den Master als Stream bereit, der Lautsprecher \
             holt ihn von diesem Rechner; Verzögerung etwa 5–8 s). Gedacht für Automix und Partys. Der Kopfhörer bleibt \
             unverzögert. Sonos: AirPlay 2 wird nicht gesprochen – Sonos läuft über UPnP.",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    ui.label(
        RichText::new(tr(
            "Firewall: Beim ersten Start fragt Windows, ob CrateDeck im Netzwerk lauschen darf – bitte erlauben: Die \
             Lautsprecher holen den Ton von diesem Rechner (Port frei gewählt, nur im lokalen Netz). mDNS/SSDP (UDP) \
             müssen erlaubt sein.",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    let rows = merge(
        &app.airplay.devices,
        &app.upnp.devices,
        &app.upnp.groups,
        &app.cfg.airplay.force_airplay1,
    );
    // Chosen speakers that are not found right now stay in the list.
    let mut extra: Vec<(Route, String, String)> = Vec::new();
    for id in &app.cfg.airplay.selected {
        if !rows.iter().any(|r| &r.key == id) {
            let n = app.cfg.airplay.names.get(id).cloned().unwrap_or(id.clone());
            extra.push((Route::AirPlay, id.clone(), n));
        }
    }
    for id in &app.cfg.upnp.selected {
        if !rows.iter().any(|r| &r.key == id) {
            let n = app.cfg.upnp.names.get(id).cloned().unwrap_or(id.clone());
            extra.push((Route::Sonos, id.clone(), n));
        }
    }
    if rows.is_empty() && extra.is_empty() {
        ui.label(RichText::new(tr("Suche Lautsprecher im Netzwerk …")).color(theme::TEXT_DIM));
    }
    let ap_status = app
        .airplay
        .output
        .as_ref()
        .map(|o| o.status())
        .unwrap_or_default();
    let delay_ap = app
        .airplay
        .output
        .as_ref()
        .map(|o| o.delay_secs())
        .unwrap_or(app.cfg.airplay.latency_secs);
    let up_status = app
        .upnp
        .status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    let mut ap_changed = false;
    let mut up_changed = false;
    egui::Grid::new("net_speakers")
        .num_columns(5)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            for h in ["Name / Raum", "Weg", "Status", "Lautstärke", "Verzögerung"] {
                ui.label(RichText::new(tr(h)).size(11.0).color(theme::TEXT_DIM));
            }
            ui.end_row();
            for r in &rows {
                row(
                    app,
                    ui,
                    r,
                    &ap_status,
                    &up_status,
                    delay_ap,
                    &mut ap_changed,
                    &mut up_changed,
                );
            }
            for (route, id, name) in &extra {
                ui.label(RichText::new(name).color(theme::TEXT_DIM));
                ui.label(route.label());
                ui.label(RichText::new(tr("nicht gefunden")).color(theme::TEXT_DIM));
                if ui.small_button(tr("entfernen")).clicked() {
                    app.cfg.airplay.selected.retain(|x| x != id);
                    app.cfg.upnp.selected.retain(|x| x != id);
                    ap_changed = true;
                    up_changed = true;
                }
                ui.label("");
                ui.end_row();
            }
        });
    if ap_changed {
        app.airplay_refresh();
    }
    if up_changed {
        app.upnp_refresh();
    }
    if let Some(e) = &app.upnp.error {
        ui.label(
            RichText::new(tf!(
                "Stream-Server konnte nicht starten: {e} – Firewall oder Port?",
                "The stream server could not start: {e} – firewall or port?"
            ))
            .color(theme::RED),
        );
    }
    ui.horizontal(|ui| {
        ui.label(tr("Ausgabe:"));
        let mut mode = app.cfg.airplay.mode;
        ui.radio_value(&mut mode, Mode::Extra, tr("zusätzlich zur Soundkarte"));
        ui.radio_value(
            &mut mode,
            Mode::Only,
            tr("nur Netzwerk (Soundkarte: nur Kopfhörer)"),
        );
        if mode != app.cfg.airplay.mode {
            app.cfg.airplay.mode = mode;
            app.airplay_refresh();
        }
    });
    ui.horizontal(|ui| {
        ui.label(tr("AirPlay Ziel-Verzögerung:"));
        ui.add(
            egui::Slider::new(&mut app.cfg.airplay.latency_secs, 0.5..=5.0)
                .suffix(" s")
                .fixed_decimals(1),
        )
        .on_hover_text(tr(
            "Größer ist stabiler im WLAN; kleiner geht nur so weit, wie der Lautsprecher es zulässt",
        ));
    });
    ui.horizontal(|ui| {
        ui.label(tr("Sonos/DLNA angezeigte Verzögerung:"));
        ui.add(
            egui::Slider::new(&mut app.cfg.upnp.display_delay_secs, 1.0..=15.0)
                .suffix(" s")
                .fixed_decimals(0),
        )
        .on_hover_text(tr(
            "Nur für die Anzeige oben: Puffer von CrateDeck plus der typische Puffer des Lautsprechers (geschätzt)",
        ));
    });
    if let Some(s) = app.network_summary() {
        ui.label(RichText::new(s).color(theme::TEXT_DIM));
    }
    ui.horizontal(|ui| {
        if ui.button(tr("Neu suchen")).clicked() {
            app.upnp.rescan();
            app.airplay_refresh();
            app.upnp_refresh();
        }
        let key = egui::Id::new("net_monitor_open");
        let mut open: bool = ui.ctx().data(|d| d.get_temp(key).unwrap_or(false));
        if ui
            .checkbox(&mut open, tr("Netzwerk-Monitor"))
            .on_hover_text(tr(
                "Zeigt, was die Geräte im Netzwerk von sich melden (AirPlay-TXT-Einträge, UPnP-Beschreibung) – zum Kopieren für einen Fehlerbericht.",
            ))
            .changed()
        {
            ui.ctx().data_mut(|d| d.insert_temp(key, open));
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn row(
    app: &mut CrateDeckApp,
    ui: &mut egui::Ui,
    r: &Row,
    ap_status: &[airplay::DeviceStatus],
    up_status: &std::collections::HashMap<String, crate::upnp_app::Status>,
    delay_ap: f64,
    ap_changed: &mut bool,
    up_changed: &mut bool,
) {
    let airplay = r.route == Route::AirPlay;
    let usable = r.unsupported.is_none();
    let mut on = if airplay {
        app.cfg.airplay.selected.contains(&r.key)
    } else {
        app.cfg.upnp.selected.contains(&r.key)
    };
    // Name with checkbox.
    ui.vertical(|ui| {
        if ui
            .add_enabled(usable, egui::Checkbox::new(&mut on, &r.name))
            .changed()
        {
            if airplay {
                if on {
                    app.cfg.airplay.selected.push(r.key.clone());
                    app.cfg.airplay.names.insert(r.key.clone(), r.name.clone());
                } else {
                    app.cfg.airplay.selected.retain(|x| x != &r.key);
                }
                *ap_changed = true;
            } else {
                if on {
                    app.cfg.upnp.selected.push(r.key.clone());
                    app.cfg.upnp.names.insert(r.key.clone(), r.name.clone());
                } else {
                    app.cfg.upnp.selected.retain(|x| x != &r.key);
                }
                *up_changed = true;
            }
        }
        if !r.model.is_empty() {
            ui.label(RichText::new(&r.model).size(10.5).color(theme::TEXT_DIM));
        }
    });
    ui.label(r.route.label());
    // Status.
    if let Some(why) = &r.unsupported {
        ui.vertical(|ui| {
            ui.label(
                RichText::new(tf!("nicht unterstützt ({why})", "not supported ({why})"))
                    .color(theme::CUE),
            );
            if airplay && why.contains("AirPlay 2") {
                let mut forced = app.cfg.airplay.force_airplay1.contains(&r.key);
                if ui
                    .checkbox(&mut forced, tr("AirPlay 1 trotzdem versuchen"))
                    .on_hover_text(tr(
                        "Manche Geräte melden sich als „nur AirPlay 2“ und nehmen AirPlay 1 doch an (Aussetzer möglich).",
                    ))
                    .changed()
                {
                    if forced {
                        app.cfg.airplay.force_airplay1.push(r.key.clone());
                    } else {
                        app.cfg.airplay.force_airplay1.retain(|x| x != &r.key);
                    }
                    *ap_changed = true;
                }
            }
        });
        ui.label("");
        ui.label("");
        ui.end_row();
        return;
    }
    if on {
        let (text, col) = if airplay {
            match ap_status.iter().find(|s| s.id == r.key) {
                Some(s) => (
                    state_text(&s.state),
                    match s.state {
                        DeviceState::Playing => theme::PLAY,
                        DeviceState::Failed(_) => theme::RED,
                        _ => theme::CUE,
                    },
                ),
                None => (tr("verbindet …").to_string(), theme::CUE),
            }
        } else {
            match up_status.get(&r.key) {
                Some(s) => (
                    status_text(s),
                    if *s == crate::upnp_app::Status::Playing {
                        theme::PLAY
                    } else {
                        theme::CUE
                    },
                ),
                None => (tr("verbindet …").to_string(), theme::CUE),
            }
        };
        ui.label(RichText::new(text).size(11.0).color(col));
    } else {
        ui.label("");
    }
    // Volume: a group shows its rooms underneath, each with its own.
    if on && airplay {
        let mut v = app.cfg.airplay.volumes.get(&r.key).copied().unwrap_or(0.5);
        if ui
            .add(egui::Slider::new(&mut v, 0.0..=1.0).show_value(false))
            .on_hover_text(tr("Lautstärke dieses Lautsprechers"))
            .changed()
        {
            app.cfg.airplay.volumes.insert(r.key.clone(), v);
            *ap_changed = true;
        }
    } else if on && r.rooms.len() <= 1 {
        let id = r
            .rooms
            .first()
            .map(|x| x.udn.clone())
            .unwrap_or(r.key.clone());
        let mut v = app.cfg.upnp.volumes.get(&id).copied().unwrap_or(0.3);
        if ui
            .add(egui::Slider::new(&mut v, 0.0..=1.0).show_value(false))
            .on_hover_text(tr("Lautstärke dieses Lautsprechers"))
            .changed()
        {
            app.cfg.upnp.volumes.insert(id, v);
            *up_changed = true;
        }
    } else {
        ui.label("");
    }
    if on {
        let d = if airplay {
            delay_ap
        } else {
            f64::from(app.cfg.upnp.display_delay_secs)
        };
        ui.label(
            RichText::new(format!("≈ {d:.1} s"))
                .size(11.0)
                .color(theme::TEXT_DIM),
        );
    } else {
        ui.label("");
    }
    ui.end_row();
    // AirPlay password.
    if airplay && on {
        if let Some(info) = app.airplay.devices.iter().find(|d| d.id == r.key).cloned() {
            if info.password {
                ui.label("");
                ui.horizontal(|ui| {
                    let key = ui.id().with(("ap_pw", &r.key));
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
                        app.set_airplay_password(&r.key, &typed);
                        typed.clear();
                    }
                    ui.data_mut(|d| d.insert_temp(key, typed));
                });
                ui.end_row();
            }
        }
    }
    // The rooms of a Sonos group, each with its own volume.
    if on && !airplay && r.rooms.len() > 1 {
        for room in &r.rooms {
            ui.label(RichText::new(format!("   └ {}", room.name)).size(11.0));
            ui.label("");
            ui.label("");
            let mut v = app.cfg.upnp.volumes.get(&room.udn).copied().unwrap_or(0.3);
            if ui
                .add(egui::Slider::new(&mut v, 0.0..=1.0).show_value(false))
                .on_hover_text(tr("Lautstärke dieses Raums"))
                .changed()
            {
                app.cfg.upnp.volumes.insert(room.udn.clone(), v);
                *up_changed = true;
            }
            ui.label("");
            ui.end_row();
        }
    }
}

/// The network monitor window: what the devices announce, to copy.
pub fn monitor_window(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let key = egui::Id::new("net_monitor_open");
    let mut open: bool = ctx.data(|d| d.get_temp(key).unwrap_or(false));
    if !open {
        return;
    }
    let mut text = String::new();
    text.push_str("# AirPlay (_raop._tcp)\n");
    for d in &app.airplay.devices {
        text.push_str(&format!(
            "{} id={} {}:{} support={:?}\n",
            d.name,
            d.id,
            d.host,
            d.port,
            d.support()
        ));
        for (k, v) in &d.raw_txt {
            text.push_str(&format!("    {k}={v}\n"));
        }
    }
    text.push_str("\n# UPnP / DLNA / Sonos\n");
    for d in &app.upnp.devices {
        text.push_str(&format!(
            "{} udn={} kind={:?} model={} {}:{} via={:?}\n    location={}\n    AVTransport={:?} RenderingControl={:?} ZoneGroupTopology={:?}\n",
            d.name, d.udn, d.kind, d.model, d.host, d.port, d.via, d.location,
            d.av_transport, d.rendering_control, d.zone_topology
        ));
    }
    for g in &app.upnp.groups {
        text.push_str(&format!(
            "group coordinator={} rooms={}\n",
            g.coordinator,
            g.label()
        ));
    }
    egui::Window::new(tr("Netzwerk-Monitor"))
        .open(&mut open)
        .default_size([620.0, 420.0])
        .show(ctx, |ui| {
            if ui.button(tr("Kopieren")).clicked() {
                ctx.copy_text(text.clone());
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add(
                    egui::Label::new(RichText::new(&text).monospace().size(11.0)).selectable(true),
                );
            });
        });
    ctx.data_mut(|d| d.insert_temp(key, open));
}
