//! Settings tab for timecode vinyl (DVS).

use crate::i18n::tr;
use core_audio::output;
use core_audio::timecode::TimecodeType;
use eframe::egui::{self, RichText};

use super::theme;
use crate::app::CrateDeckApp;

/// Draw the "Timecode" settings tab.
pub fn timecode_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(
        RichText::new(tr(
            "Timecode-Vinyl (DVS): Plattenspieler mit Timecode-Platten steuern die Decks. \
             Die Plattenspieler werden an die Eingänge eines Audio-Interfaces angeschlossen \
             (Phono/Line-Umschalter beachten). CrateDeck arbeitet im relativen Modus: Tempo, \
             Richtung und Scratches folgen der Platte, Nadel anheben stoppt das Deck. \
             Den Modus pro Deck mit der Taste VINYL einschalten.",
        ))
        .color(theme::TEXT_DIM),
    );
    ui.add_space(6.0);
    let mut tc = app.cfg.timecode.clone();
    if app.settings.tc_host.as_ref() != Some(&tc.host) {
        app.settings.tc_devices = output::list_input_devices(tc.host.as_deref());
        app.settings.tc_host = Some(tc.host.clone());
    }
    let enable_clicked = ui
        .checkbox(&mut tc.enabled, tr("Timecode-Eingang aktivieren"))
        .changed();
    egui::Grid::new("tc_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label(tr("Treiber"));
            egui::ComboBox::from_id_salt("tc_host")
                .width(260.0)
                .selected_text(tc.host.clone().unwrap_or_else(|| tr("Standard").into()))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(tc.host.is_none(), tr("Standard"))
                        .clicked()
                    {
                        tc.host = None;
                        tc.device = None;
                    }
                    for h in output::list_hosts() {
                        if ui
                            .selectable_label(tc.host.as_deref() == Some(h.as_str()), &h)
                            .clicked()
                        {
                            tc.host = Some(h);
                            tc.device = None;
                        }
                    }
                });
            ui.end_row();

            ui.label(tr("Eingang"));
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("tc_device")
                    .width(260.0)
                    .selected_text(
                        tc.device
                            .clone()
                            .unwrap_or_else(|| tr("Standard-Eingang").into()),
                    )
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(tc.device.is_none(), tr("Standard-Eingang"))
                            .clicked()
                        {
                            tc.device = None;
                        }
                        for d in &app.settings.tc_devices {
                            let label =
                                tf!("{} ({} Kanäle)", "{} ({} channels)", d.name, d.max_channels);
                            if ui
                                .selectable_label(
                                    tc.device.as_deref() == Some(d.name.as_str()),
                                    label,
                                )
                                .clicked()
                            {
                                tc.device = Some(d.name.clone());
                            }
                        }
                    });
                if ui
                    .button("↻")
                    .on_hover_text(tr("Eingänge neu suchen"))
                    .clicked()
                {
                    app.settings.tc_host = None;
                }
            });
            ui.end_row();

            ui.label(tr("Timecode"));
            egui::ComboBox::from_id_salt("tc_kind")
                .width(260.0)
                .selected_text(tr(tc.kind.label()))
                .show_ui(ui, |ui| {
                    for k in TimecodeType::ALL {
                        ui.selectable_value(&mut tc.kind, k, tr(k.label()));
                    }
                });
            ui.end_row();

            ui.label("");
            ui.checkbox(&mut tc.rpm45, tr("Platten laufen mit 45 U/min"));
            ui.end_row();

            let max_ch = app
                .settings
                .tc_devices
                .iter()
                .find(|d| Some(&d.name) == tc.device.as_ref())
                .or_else(|| app.settings.tc_devices.iter().find(|d| d.is_default))
                .map(|d| d.max_channels as u32)
                .unwrap_or(4)
                .max(2);
            for d in 0..core_audio::NUM_DECKS {
                ui.label(format!("Deck {}", crate::shortcuts::deck_letter(d)));
                ui.horizontal(|ui| {
                    let label = |c: Option<u32>| match c {
                        Some(c) => tf!("Eingang {}/{}", "Input {}/{}", c + 1, c + 2),
                        None => "aus".to_string(),
                    };
                    egui::ComboBox::from_id_salt(("tc_ch", d))
                        .selected_text(label(tc.channels[d]))
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(tc.channels[d].is_none(), tr("aus"))
                                .clicked()
                            {
                                tc.channels[d] = None;
                            }
                            let mut c = 0;
                            while c + 1 < max_ch {
                                if ui
                                    .selectable_label(tc.channels[d] == Some(c), label(Some(c)))
                                    .clicked()
                                {
                                    tc.channels[d] = Some(c);
                                }
                                c += 2;
                            }
                        });
                    ui.checkbox(&mut tc.invert[d], tr("Richtung umkehren"));
                    signal_meter(app, ui, d);
                });
                ui.end_row();
            }
        });
    let changed = tc != app.cfg.timecode;
    ui.add_space(6.0);
    let apply = ui
        .button(RichText::new(tr("Übernehmen")).strong())
        .clicked();
    if changed {
        app.cfg.timecode = tc;
    }
    if apply || enable_clicked {
        app.restart_timecode();
        if !app.demo_mode {
            app.cfg.save();
        }
    }
    match (app.engine.timecode_input(), &app.timecode_error) {
        (Some(i), _) => {
            ui.label(
                RichText::new(tf!(
                    "● Aktiv: {} – {} Hz, {} Kanäle",
                    "● Active: {} – {} Hz, {} channels",
                    i.device,
                    i.sample_rate,
                    i.channels
                ))
                .color(theme::PLAY),
            );
        }
        (None, Some(e)) => {
            ui.label(RichText::new(tf!("Fehler: {e}", "Error: {e}")).color(theme::RED));
        }
        _ => {
            ui.label(RichText::new(tr("Aus")).color(theme::TEXT_DIM));
        }
    }
    ui.label(
        RichText::new(tr(
            "Tipp: Die Signalanzeige sollte bei laufender Platte grün sein. Läuft das Deck \
             rückwärts, „Richtung umkehren“ aktivieren. Absoluter Modus (Nadelposition = \
             Trackposition) wird noch nicht unterstützt.",
        ))
        .color(theme::TEXT_DIM),
    );
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(50));
}

/// Live signal quality bar + platter speed of one deck.
pub fn signal_meter(app: &CrateDeckApp, ui: &mut egui::Ui, d: usize) {
    let p = &app.engine.shared.decks[d];
    let q = p.vinyl_signal.get();
    let (r, _) = ui.allocate_exact_size(egui::vec2(90.0, 12.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 2.0, theme::METER_BG);
    let fill = egui::Rect::from_min_size(r.min, egui::vec2(r.width() * q, r.height()));
    let col = if q > 0.6 {
        theme::PLAY
    } else if q > 0.25 {
        theme::CUE
    } else {
        theme::RED
    };
    ui.painter().rect_filled(fill, 2.0, col);
    ui.label(
        RichText::new(format!("{:+7.1} %", (p.vinyl_speed.get() - 1.0) * 100.0))
            .monospace()
            .color(theme::TEXT_DIM),
    )
    .on_hover_text(tr(
        "Tempo der Platte relativ zu 0 % (stehende Platte = −100 %)",
    ));
}
