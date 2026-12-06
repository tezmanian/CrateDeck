//! Live input as a deck, the microphone channel and the input settings.

use core_audio::{Command, LIVE_TRACK_ID};
use eframe::egui::{self, vec2, Align2, Color32, FontId, RichText, Sense, Stroke};

use super::theme;
use super::widgets::{self, ButtonStyle};
use crate::app::CrateDeckApp;
use crate::i18n::tr;
use crate::shortcuts::deck_letter;

/// Samples of the rolling waveform (one per frame of the GUI, ≈ 8 s).
const WAVE_LEN: usize = 240;

/// Is a live input device running?
pub fn input_available(app: &CrateDeckApp) -> bool {
    app.engine.shared.live.rate.get() != 0
}

/// Switch a deck between live input and its normal (track) mode.
pub fn toggle_live(app: &mut CrateDeckApp, d: usize) {
    let sh = app.engine.shared.clone();
    let p = &sh.decks[d];
    if p.live.get() {
        p.live.set(false);
        p.live_bpm.set(0.0);
        app.engine.send(Command::Eject(d));
        return;
    }
    if !input_available(app) {
        app.settings.open = true;
        app.settings.tab = 1;
        app.set_status(
            tr("Live-Eingang: zuerst unter Einstellungen → Timecode einen Eingang aktivieren"),
            true,
        );
        return;
    }
    p.vinyl.set(false);
    p.live_bpm.set(0.0);
    p.live_clip.set(false);
    app.decks[d].loaded = None;
    p.live.set(true);
    app.engine.send(Command::Load {
        deck: d,
        track: std::sync::Arc::new(core_audio::TrackBuffer::new(
            LIVE_TRACK_ID,
            vec![0.0; 4],
            48_000,
        )),
        grid: std::sync::Arc::new(analysis::grid::BeatGrid::constant(120.0, 0.0)),
        cue_point: 0.0,
        hot_cues: [None; core_audio::HOT_CUES],
        start_at: 0.0,
        play: true,
    });
}

/// Top area of a live deck: LIVE header and the rolling waveform.
pub fn top(app: &mut CrateDeckApp, ui: &mut egui::Ui, d: usize) {
    let sh = app.engine.shared.clone();
    let p = &sh.decks[d];
    let color = theme::deck_color(d);
    let ok = input_available(app);
    ui.horizontal(|ui| {
        let (badge, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
        ui.painter().rect_filled(badge, 4.0, color);
        ui.painter().text(
            badge.center(),
            Align2::CENTER_CENTER,
            deck_letter(d),
            theme::semibold(15.0),
            theme::BG,
        );
        ui.label(RichText::new("LIVE").color(theme::RED).strong().size(15.0));
        let bpm = p.live_bpm.get();
        let conf = p.live_conf.get();
        if bpm > 0.0 {
            ui.label(RichText::new(format!("{bpm:.1} BPM")).font(theme::semibold(17.0)))
                .on_hover_text(tf!(
                    "Live erkannter Takt (Sicherheit {:.0} %)",
                    "Tempo found live (confidence {:.0} %)",
                    conf * 100.0
                ));
            // Beat phase as four dots.
            let phase = p.live_phase.get();
            let beat = (phase * 4.0) as usize % 4;
            let (r, _) = ui.allocate_exact_size(vec2(56.0, 14.0), Sense::hover());
            for i in 0..4 {
                let c = egui::pos2(r.left() + 7.0 + i as f32 * 14.0, r.center().y);
                ui.painter().circle_filled(
                    c,
                    4.0,
                    if i == beat {
                        theme::PLAY
                    } else {
                        theme::METER_BG
                    },
                );
            }
        } else {
            ui.label(RichText::new(tr("Takt wird gesucht …")).color(theme::TEXT_DIM));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !ok {
                ui.label(RichText::new(tr("kein Eingang")).color(theme::RED));
            } else {
                ui.label(
                    RichText::new(format!("{:.0} ms", sh.live.latency_ms.get()))
                        .monospace()
                        .color(theme::TEXT_DIM),
                )
                .on_hover_text(tr("Verzögerung des Live-Eingangs bis zum Mixer"));
            }
        });
    });
    // Rolling waveform: the level of the last seconds, newest at the right.
    let id = egui::Id::new(("live_wave", d));
    let mut wave: Vec<f32> = ui.ctx().data_mut(|m| m.get_temp(id).unwrap_or_default());
    wave.push(p.live_level.get());
    if wave.len() > WAVE_LEN {
        wave.remove(0);
    }
    let h = 84.0;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    ui.painter().rect_filled(r, 4.0, theme::METER_BG);
    let step = r.width() / WAVE_LEN as f32;
    let x0 = r.right() - wave.len() as f32 * step;
    for (i, v) in wave.iter().enumerate() {
        let hh = (v.clamp(0.0, 1.0)).sqrt() * (h * 0.48);
        let x = x0 + i as f32 * step;
        ui.painter().line_segment(
            [
                egui::pos2(x, r.center().y - hh),
                egui::pos2(x, r.center().y + hh),
            ],
            Stroke::new(step.max(1.0), color),
        );
    }
    ui.ctx().data_mut(|m| m.insert_temp(id, wave));
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
}

/// Lower area of a live deck: gain, level, clip warning, sync master.
pub fn controls(app: &mut CrateDeckApp, ui: &mut egui::Ui, d: usize) {
    let sh = app.engine.shared.clone();
    let p = &sh.decks[d];
    ui.horizontal(|ui| {
        ui.label(tr("Eingangspegel"));
        let mut g = p.live_gain_db.get();
        if ui
            .add(egui::Slider::new(&mut g, -12.0..=24.0).suffix(" dB"))
            .changed()
        {
            p.live_gain_db.set(g);
        }
        let lvl = p.live_level.get();
        let (r, _) = ui.allocate_exact_size(vec2(120.0, 12.0), Sense::hover());
        ui.painter().rect_filled(r, 2.0, theme::METER_BG);
        let fill =
            egui::Rect::from_min_size(r.min, vec2(r.width() * lvl.clamp(0.0, 1.0), r.height()));
        ui.painter().rect_filled(
            fill,
            2.0,
            if lvl > 0.9 {
                theme::RED
            } else if lvl > 0.6 {
                theme::CUE
            } else {
                theme::PLAY
            },
        );
        let clip = p.live_clip.get();
        let resp = widgets::dj_button(
            ui,
            "CLIP",
            vec2(42.0, 20.0),
            ButtonStyle {
                color: theme::RED,
                active: clip,
                text_size: 10.0,
            },
        )
        .on_hover_text(tr(
            "Der Eingang übersteuert – Pegel senken. Klick setzt die Anzeige zurück.",
        ));
        if resp.clicked() {
            p.live_clip.set(false);
        }
    });
    ui.horizontal(|ui| {
        let master = sh.deck_status[d].sync.get();
        if widgets::dj_button(
            ui,
            "SYNC MASTER",
            vec2(110.0, 22.0),
            ButtonStyle {
                color: theme::LOOP,
                active: master,
                text_size: 10.5,
            },
        )
        .on_hover_text(tr(
            "Das Live-Tempo wird Sync-Master: Track-Decks, MIDI Clock und Link folgen ihm. \
             Das Live-Deck selbst folgt nie.",
        ))
        .clicked()
        {
            app.engine.send(Command::SetSync {
                deck: d,
                on: !master,
            });
        }
        let mut direct = sh.live.direct.get();
        if ui
            .checkbox(&mut direct, tr("Monitor direkt"))
            .on_hover_text(tr(
                "Kürzeste Pufferung des Live-Eingangs (geringere Verzögerung, \
                 empfindlicher gegen Aussetzer).",
            ))
            .changed()
        {
            sh.live.direct.set(direct);
        }
    });
    ui.label(
        RichText::new(tr(
            "Live-Deck: kein Suchen, Cue oder Loop – Kanal-EQ, Filter, Effekte und PFL wirken wie bei einem Track.",
        ))
        .color(theme::TEXT_DIM)
        .font(FontId::proportional(11.5)),
    );
}

/// Small MIC controls for the mixer bar: on, talkover, level.
pub fn mic_bar(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let sh = app.engine.shared.clone();
    let m = &sh.mic;
    let ok = input_available(app) && app.cfg.timecode.mic_channel.is_some();
    ui.add_enabled_ui(ok, |ui| {
        let on = m.on.get();
        if widgets::dj_button(
            ui,
            "MIC",
            vec2(34.0, 20.0),
            ButtonStyle {
                color: theme::PLAY,
                active: on,
                text_size: 9.5,
            },
        )
        .on_hover_text(if ok {
            tr("Mikrofon auf den Master (Einstellungen → Timecode für Pegel, EQ, Talkover)")
        } else {
            tr("Kein Mikrofon: Eingang und Mikrofonkanal unter Einstellungen → Timecode wählen")
        })
        .clicked()
        {
            m.on.set(!on);
            if !on {
                m.clip.set(false);
            }
        }
        let talk = m.talk_on.get();
        if widgets::dj_button(
            ui,
            "TALK",
            vec2(34.0, 20.0),
            ButtonStyle {
                color: theme::CUE,
                active: talk,
                text_size: 9.5,
            },
        )
        .on_hover_text(tr(
            "Talkover: die Musik wird leiser, solange gesprochen wird",
        ))
        .clicked()
        {
            m.talk_on.set(!talk);
        }
        let (r, _) = ui.allocate_exact_size(vec2(24.0, 10.0), Sense::hover());
        ui.painter().rect_filled(r, 2.0, theme::METER_BG);
        let lvl = m.level.get().clamp(0.0, 1.0);
        ui.painter().rect_filled(
            egui::Rect::from_min_size(r.min, vec2(r.width() * lvl, r.height())),
            2.0,
            if m.clip.get() {
                theme::RED
            } else {
                theme::PLAY
            },
        );
    });
}

/// Settings block: input channels for live decks, microphone, latency.
pub fn settings_block(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let sh = app.engine.shared.clone();
    let ok = input_available(app);
    ui.add_space(8.0);
    ui.separator();
    ui.label(RichText::new(tr("Live-Eingang und Mikrofon")).strong());
    if !ok {
        ui.label(
            RichText::new(tr(
                "Kein Eingang aktiv – oben „Timecode lesen“ einschalten und ein Gerät wählen. \
                 Die Live-Funktionen sind bis dahin abgeschaltet.",
            ))
            .color(theme::TEXT_DIM),
        );
    }
    ui.label(
        RichText::new(tr(
            "Je Deck wählt der Eingangskanal oben die Quelle; ob das Deck Timecode, Live-Signal \
             oder einen Track abspielt, steht an den Tasten VINYL und LIVE des Decks.",
        ))
        .color(theme::TEXT_DIM),
    );
    ui.add_enabled_ui(ok || app.cfg.timecode.enabled, |ui| {
        let mut tc = app.cfg.timecode.clone();
        let max_ch = app
            .settings
            .tc_devices
            .iter()
            .find(|d| Some(&d.name) == tc.device.as_ref())
            .or_else(|| app.settings.tc_devices.iter().find(|d| d.is_default))
            .map(|d| d.max_channels as u32)
            .unwrap_or(4)
            .max(1);
        ui.horizontal(|ui| {
            ui.label(tr("Mikrofon-Eingang"));
            let label = |c: Option<u32>| match c {
                Some(c) => tf!("Eingang {}", "Input {}", c + 1),
                None => tr("aus").to_string(),
            };
            egui::ComboBox::from_id_salt("tc_mic_ch")
                .selected_text(label(tc.mic_channel))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(tc.mic_channel.is_none(), tr("aus"))
                        .clicked()
                    {
                        tc.mic_channel = None;
                    }
                    for c in 0..max_ch {
                        if ui
                            .selectable_label(tc.mic_channel == Some(c), label(Some(c)))
                            .clicked()
                        {
                            tc.mic_channel = Some(c);
                        }
                    }
                });
            if tc != app.cfg.timecode {
                app.cfg.timecode = tc;
                app.restart_timecode();
                if !app.demo_mode {
                    app.cfg.save();
                }
            }
        });
    });
    let m = &sh.mic;
    let slider = |ui: &mut egui::Ui,
                  label: &str,
                  v: &core_audio::atomic::AtomicF32,
                  lo: f32,
                  hi: f32,
                  unit: &str| {
        ui.horizontal(|ui| {
            ui.label(label);
            let mut x = v.get();
            if ui
                .add(egui::Slider::new(&mut x, lo..=hi).suffix(unit.to_string()))
                .changed()
            {
                v.set(x);
            }
        });
    };
    slider(ui, tr("Mikrofon-Pegel"), &m.gain_db, -20.0, 30.0, " dB");
    slider(ui, tr("Bässe"), &m.low_db, -12.0, 12.0, " dB");
    slider(ui, tr("Höhen"), &m.high_db, -12.0, 12.0, " dB");
    let mut phones = m.to_phones.get();
    if ui
        .checkbox(&mut phones, tr("Mikrofon auch auf den Kopfhörer"))
        .changed()
    {
        m.to_phones.set(phones);
    }
    ui.add_space(4.0);
    ui.label(RichText::new(tr("Talkover")).strong());
    let mut talk = m.talk_on.get();
    if ui.checkbox(&mut talk, tr("Talkover aktiv")).changed() {
        m.talk_on.set(talk);
    }
    slider(ui, tr("Absenkung"), &m.talk_duck_db, 3.0, 24.0, " dB");
    slider(ui, tr("Schwelle"), &m.talk_threshold_db, -60.0, -6.0, " dB");
    slider(ui, tr("Einsatz"), &m.talk_attack_ms, 2.0, 300.0, " ms");
    slider(
        ui,
        tr("Ausklingen"),
        &m.talk_release_ms,
        50.0,
        3000.0,
        " ms",
    );
    ui.horizontal(|ui| {
        let red = m.ducking_db.get();
        ui.label(
            RichText::new(tf!(
                "Musik gerade −{:.1} dB",
                "Music lowered by {:.1} dB",
                red
            ))
            .color(if red > 0.5 {
                theme::CUE
            } else {
                theme::TEXT_DIM
            }),
        );
        if m.clip.get() {
            ui.label(
                RichText::new(tr("Mikrofon übersteuert")).color(Color32::from_rgb(230, 80, 80)),
            );
        }
    });
    ui.add_space(4.0);
    if ok {
        ui.label(
            RichText::new(tf!(
                "Latenz Live-Eingang: ca. {:.0} ms (zusätzlich zur Treiberlatenz)",
                "Live input latency: about {:.0} ms (on top of the driver latency)",
                sh.live.latency_ms.get()
            ))
            .color(theme::TEXT_DIM),
        );
    }
    ctx_repaint(ui);
}

fn ctx_repaint(ui: &egui::Ui) {
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(100));
}
