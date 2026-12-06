//! The parts of Settings → Streaming that belong to the network: the list
//! of network speakers (Sonos, DLNA), the local stream server, the network
//! monitor, and the delay in the top bar.

use eframe::egui::{self, RichText};

use super::theme;
use crate::app::CrateDeckApp;
use crate::config::Mode;
use crate::i18n::tr;
use crate::netspeakers::{merge, Row};
use crate::upnp_app::{status_text, Status};

/// A section heading that scrolls into view when asked for.
pub fn heading(app: &mut CrateDeckApp, ui: &mut egui::Ui, text: &str, key: &str) {
    let r = ui.label(RichText::new(text).strong().size(15.0));
    if app.settings.focus == Some(key) {
        r.scroll_to_me(Some(egui::Align::TOP));
        app.settings.focus = None;
    }
}

/// Network speakers: Sonos and DLNA.
pub fn speakers_section(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    heading(app, ui, tr("Netzwerk-Lautsprecher"), "speakers");
    ui.label(
        RichText::new(tr(
            "CrateDeck spielt den Master auf Sonos und andere DLNA-/UPnP-Lautsprecher im Netzwerk: Es stellt den Master \
             als Stream bereit (siehe „Lokaler Stream-Server“ unten), der Lautsprecher holt ihn von diesem Rechner. \
             Die Verzögerung beträgt mehrere Sekunden – gedacht für Automix und Partys. Der Kopfhörer bleibt \
             unverzögert.",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    ui.label(
        RichText::new(tr(
            "Firewall: Beim ersten Start fragt Windows, ob CrateDeck im Netzwerk lauschen darf – bitte erlauben: Die \
             Lautsprecher holen den Ton von diesem Rechner (Port frei gewählt, nur im lokalen Netz). SSDP (UDP) muss \
             erlaubt sein.",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    let rows = merge(&app.upnp.devices, &app.upnp.groups);
    // Chosen speakers that are not found right now stay in the list.
    let extra: Vec<(String, String)> = app
        .cfg
        .upnp
        .selected
        .iter()
        .filter(|id| !rows.iter().any(|r| &r.key == *id))
        .map(|id| {
            (
                id.clone(),
                app.cfg.upnp.names.get(id).cloned().unwrap_or(id.clone()),
            )
        })
        .collect();
    if rows.is_empty() && extra.is_empty() {
        ui.label(RichText::new(tr("Suche Lautsprecher im Netzwerk …")).color(theme::TEXT_DIM));
    }
    let up_status = app
        .upnp
        .status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    let mut changed = false;
    egui::Grid::new("net_speakers")
        .num_columns(5)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            for h in ["Name / Raum", "Weg", "Status", "Lautstärke", "Verzögerung"] {
                ui.label(RichText::new(tr(h)).size(11.0).color(theme::TEXT_DIM));
            }
            ui.end_row();
            for r in &rows {
                row(app, ui, r, &up_status, &mut changed);
            }
            for (id, name) in &extra {
                ui.label(RichText::new(name).color(theme::TEXT_DIM));
                ui.label("");
                ui.label(RichText::new(tr("nicht gefunden")).color(theme::TEXT_DIM));
                if ui.small_button(tr("entfernen")).clicked() {
                    app.cfg.upnp.selected.retain(|x| x != id);
                    changed = true;
                }
                ui.label("");
                ui.end_row();
            }
        });
    if changed {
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
        let mut mode = app.cfg.upnp.mode;
        ui.radio_value(&mut mode, Mode::Extra, tr("zusätzlich zur Soundkarte"));
        ui.radio_value(
            &mut mode,
            Mode::Only,
            tr("nur Netzwerk (Soundkarte: nur Kopfhörer)"),
        );
        app.cfg.upnp.mode = mode;
    });
    ui.horizontal(|ui| {
        ui.label(tr("Angezeigte Verzögerung:"));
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
    if ui.button(tr("Neu suchen")).clicked() {
        app.upnp.rescan();
        app.upnp_refresh();
    }
}

fn row(
    app: &mut CrateDeckApp,
    ui: &mut egui::Ui,
    r: &Row,
    up_status: &std::collections::HashMap<String, Status>,
    changed: &mut bool,
) {
    let usable = r.unsupported.is_none();
    let mut on = app.cfg.upnp.selected.contains(&r.key);
    ui.vertical(|ui| {
        if ui
            .add_enabled(usable, egui::Checkbox::new(&mut on, &r.name))
            .changed()
        {
            if on {
                app.cfg.upnp.selected.push(r.key.clone());
                app.cfg.upnp.names.insert(r.key.clone(), r.name.clone());
            } else {
                app.cfg.upnp.selected.retain(|x| x != &r.key);
            }
            *changed = true;
        }
        if !r.model.is_empty() {
            ui.label(RichText::new(&r.model).size(10.5).color(theme::TEXT_DIM));
        }
    });
    ui.label(r.route.label());
    if let Some(why) = &r.unsupported {
        ui.label(
            RichText::new(tf!("nicht unterstützt ({why})", "not supported ({why})"))
                .color(theme::CUE),
        );
        ui.label("");
        ui.label("");
        ui.end_row();
        return;
    }
    if on {
        let (text, col) = match up_status.get(&r.key) {
            Some(s) => (
                status_text(s),
                if *s == Status::Playing {
                    theme::PLAY
                } else {
                    theme::CUE
                },
            ),
            None => (tr("verbindet …").to_string(), theme::CUE),
        };
        ui.label(RichText::new(text).size(11.0).color(col));
    } else {
        ui.label("");
    }
    // A group shows its rooms underneath, each with its own volume.
    if on && r.rooms.len() <= 1 {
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
            *changed = true;
        }
    } else {
        ui.label("");
    }
    if on {
        ui.label(
            RichText::new(format!("≈ {:.0} s", app.cfg.upnp.display_delay_secs))
                .size(11.0)
                .color(theme::TEXT_DIM),
        );
    } else {
        ui.label("");
    }
    ui.end_row();
    if on && r.rooms.len() > 1 {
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
                *changed = true;
            }
            ui.label("");
            ui.end_row();
        }
    }
}

/// The local stream server: interface, port, the address to copy, format.
pub fn server_section(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    heading(app, ui, tr("Lokaler Stream-Server"), "server");
    ui.label(
        RichText::new(tr(
            "CrateDeck bietet den Master hier selbst als Stream an: Die Netzwerk-Lautsprecher holen ihn von dieser \
             Adresse, und jeder andere Player im Netzwerk kann sie öffnen (VLC, ein Radio-Client …). Die Adresse \
             enthält ein zufälliges Kennwort; ausgeliefert wird nur dieser eine Stream, keine Dateien. Der Server \
             lauscht nur auf der gewählten Netzwerkkarte.",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(tr("Netzwerkkarte:"));
        let current = app.cfg.upnp.interface.clone().unwrap_or_else(|| {
            tr("automatisch (die, über die der Lautsprecher erreichbar ist)").to_string()
        });
        egui::ComboBox::from_id_salt("stream_interface")
            .width(300.0)
            .selected_text(current)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(
                        app.cfg.upnp.interface.is_none(),
                        tr("automatisch (die, über die der Lautsprecher erreichbar ist)"),
                    )
                    .clicked()
                {
                    app.cfg.upnp.interface = None;
                    changed = true;
                }
                for ip in upnp_out::ssdp::local_interfaces() {
                    let s = ip.to_string();
                    if ui
                        .selectable_label(app.cfg.upnp.interface.as_deref() == Some(s.as_str()), &s)
                        .clicked()
                    {
                        app.cfg.upnp.interface = Some(s);
                        changed = true;
                    }
                }
            });
    });
    ui.horizontal(|ui| {
        ui.label(tr("Port:"));
        let mut port = i32::from(app.cfg.upnp.port);
        if ui
            .add(egui::DragValue::new(&mut port).range(0..=65_535))
            .on_hover_text(tr("0 = ein freier Port wird gewählt"))
            .changed()
        {
            app.cfg.upnp.port = port.clamp(0, 65_535) as u16;
            changed = true;
        }
        ui.label(
            RichText::new(tr("0 = automatisch"))
                .size(11.0)
                .color(theme::TEXT_DIM),
        );
    });
    if ui
        .checkbox(
            &mut app.cfg.upnp.serve_always,
            tr("Stream auch ohne gewählten Lautsprecher anbieten"),
        )
        .changed()
    {
        changed = true;
    }
    ui.label(
        RichText::new(tr(
            "Format: MP3, 320 kbit/s, 44,1 kHz (fest – am zuverlässigsten auf Sonos)",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    let urls = app.stream_urls();
    if urls.is_empty() {
        ui.label(
            RichText::new(tr("Der Server läuft, sobald ein Lautsprecher gewählt ist (oder oben „auch ohne Lautsprecher“)."))
                .color(theme::TEXT_DIM),
        );
    } else {
        ui.label(tr("Adresse:"));
        for u in &urls {
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new(u).monospace().size(11.5)).selectable(true));
                if ui.small_button(tr("Kopieren")).clicked() {
                    ui.ctx().copy_text(u.clone());
                }
            });
        }
        let n = app.upnp.clients();
        ui.label(
            RichText::new(tf!("{n} Hörer verbunden", "{n} listener(s) connected"))
                .size(11.0)
                .color(theme::TEXT_DIM),
        );
    }
    if changed {
        app.upnp_refresh();
    }
}

/// The network monitor (collapsed): what the devices announce.
pub fn monitor_section(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    egui::CollapsingHeader::new(RichText::new(tr("Netzwerk-Monitor")).strong().size(15.0))
        .id_salt("net_monitor")
        .default_open(false)
        .show(ui, |ui| {
            ui.label(
                RichText::new(tr(
                    "Zeigt, was die Geräte im Netzwerk von sich melden (UPnP-Beschreibung, Sonos-Gruppen) – zum Kopieren für einen Fehlerbericht.",
                ))
                .size(11.0)
                .color(theme::TEXT_DIM),
            );
            let mut text = String::from("# UPnP / DLNA / Sonos\n");
            for d in &app.upnp.devices {
                text.push_str(&format!(
                    "{} udn={} kind={:?} model={} {}:{} via={:?}\n    location={}\n    AVTransport={:?} RenderingControl={:?} ZoneGroupTopology={:?}\n",
                    d.name, d.udn, d.kind, d.model, d.host, d.port, d.via, d.location,
                    d.av_transport, d.rendering_control, d.zone_topology
                ));
            }
            for g in &app.upnp.groups {
                text.push_str(&format!("group coordinator={} rooms={}\n", g.coordinator, g.label()));
            }
            if ui.button(tr("Kopieren")).clicked() {
                ui.ctx().copy_text(text.clone());
            }
            ui.add(egui::Label::new(RichText::new(&text).monospace().size(11.0)).selectable(true));
        });
}

/// The delay shown next to the audio output in the top bar; a click opens
/// Settings → Streaming at the speakers.
pub fn top_bar_label(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    if let Some(s) = app.network_summary() {
        let r = ui
            .add(
                egui::Label::new(RichText::new(s).size(11.5).color(theme::CUE))
                    .sense(egui::Sense::click()),
            )
            .on_hover_text(tr(
                "Die Lautsprecher spielen später als der Kopfhörer (Netzwerk-Verzögerung). Klick: Einstellungen → Streaming",
            ));
        if r.clicked() {
            app.settings.open = true;
            app.settings.page = super::settings::Page::Streaming;
            app.settings.focus = Some("speakers");
        }
    }
}
