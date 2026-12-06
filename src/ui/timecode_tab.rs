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
             (Phono/Line-Umschalter beachten). Im relativen Modus (Standard) folgen Tempo, \
             Richtung und Scratches der Platte, im absoluten Modus auch die Nadelposition; \
             Nadel anheben stoppt das Deck. \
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
    absolute_panel(app, ui);
    ui.label(
        RichText::new(tr(
            "Tipp: Die Signalanzeige sollte bei laufender Platte grün sein. Läuft das Deck \
             rückwärts, „Richtung umkehren“ aktivieren. Im absoluten Modus entspricht die \
             Nadelposition der Trackposition, im relativen folgt das Deck nur der Bewegung.",
        ))
        .color(theme::TEXT_DIM),
    );
    super::live_ui::settings_block(app, ui);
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

/// Timecode modes of a deck (values of `DeckParams::tc_mode`).
const MODES: [(u32, &str); 3] = [(0, "Absolut"), (1, "Relativ"), (2, "Intern")];

/// Per deck: mode, record position, quality, record end, X/Y scope.
fn absolute_panel(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.add_space(8.0);
    ui.label(RichText::new(tr("Modus je Deck")).strong());
    let sh = app.engine.shared.clone();
    for d in 0..core_audio::NUM_DECKS {
        if app.cfg.timecode.channels[d].is_none() {
            continue;
        }
        let p = &sh.decks[d];
        ui.horizontal(|ui| {
            ui.label(format!("Deck {}", crate::shortcuts::deck_letter(d)));
            let cur = p.tc_mode.get();
            let name = MODES.iter().find(|m| m.0 == cur).map_or("?", |m| m.1);
            egui::ComboBox::from_id_salt(("tc_mode", d))
                .width(100.0)
                .selected_text(tr(name))
                .show_ui(ui, |ui| {
                    for (v, n) in MODES {
                        if ui.selectable_label(cur == v, tr(n)).clicked() {
                            // Switching never moves the deck: absolute mode
                            // only follows the record once a position is read.
                            p.tc_mode.set(v);
                            p.tc_auto_switched.set(false);
                        }
                    }
                })
                .response
                .on_hover_text(tr(
                    "Absolut: Nadelposition = Trackposition. Relativ: das Deck folgt nur der \
                     Bewegung. Intern: Platte ignorieren, Deck läuft normal.",
                ));
            let pos = p.tc_pos.get();
            let q = p.tc_abs_quality.get();
            if pos >= 0.0 {
                let s = pos as u32;
                ui.label(
                    RichText::new(format!(
                        "{}:{:02}.{}",
                        s / 60,
                        s % 60,
                        (pos.fract() * 10.0) as u32
                    ))
                    .monospace(),
                );
            } else {
                ui.label(RichText::new(tr("keine Position")).color(theme::TEXT_DIM));
            }
            let (r, _) = ui.allocate_exact_size(egui::vec2(60.0, 10.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 2.0, theme::METER_BG);
            let fill = egui::Rect::from_min_size(r.min, egui::vec2(r.width() * q, r.height()));
            ui.painter()
                .rect_filled(fill, 2.0, if q > 0.6 { theme::PLAY } else { theme::CUE });
            let rem = p.tc_remaining.get();
            if pos >= 0.0 && rem < 30.0 {
                ui.label(
                    RichText::new(tf!(
                        "Plattenende in {} s",
                        "Record end in {} s",
                        rem.max(0.0) as u32
                    ))
                    .color(theme::RED)
                    .strong(),
                );
            }
            if p.tc_auto_switched.get() {
                ui.label(
                    RichText::new(tr("am Plattenende auf Relativ umgeschaltet")).color(theme::CUE),
                );
            }
            scope(ui, p);
        });
    }
}

/// X/Y scope of the carrier: a circle means a healthy stereo signal.
fn scope(ui: &mut egui::Ui, p: &core_audio::params::DeckParams) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(44.0, 44.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 3.0, theme::METER_BG);
    let c = r.center();
    let k = r.width() * 0.45;
    for i in 0..64 {
        let x = p.tc_scope[i * 2].get().clamp(-1.0, 1.0);
        let y = p.tc_scope[i * 2 + 1].get().clamp(-1.0, 1.0);
        ui.painter().circle_filled(
            egui::pos2(c.x + x * k * 2.0, c.y - y * k * 2.0),
            1.0,
            theme::PLAY,
        );
    }
}
