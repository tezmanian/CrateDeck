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
        app.settings.page = super::settings::Page::Inputs;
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

/// The microphone area of the mixer: MIC (on the master), TALK (talkover) and
/// the level. Without a microphone input assigned only a small hint is shown.
pub fn mic_area(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let sh = app.engine.shared.clone();
    let m = &sh.mic;
    let configured = app.cfg.timecode.mic_channel.is_some();
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(5, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if !configured {
                    ui.label(
                        RichText::new(tr("Mikrofon"))
                            .size(12.0)
                            .strong()
                            .color(theme::LABEL),
                    );
                    if ui
                        .small_button(tr("Mikrofon einrichten …"))
                        .on_hover_text(tr(
                            "Einstellungen → Eingänge: einen Eingangskanal als Mikrofon zuordnen",
                        ))
                        .clicked()
                    {
                        app.open_settings(crate::ui::settings::Page::Inputs, Some("mic"));
                    }
                    return;
                }
                let ok = input_available(app);
                ui.add_enabled_ui(ok, |ui| {
                    ui.label(
                        RichText::new(tr("Mikrofon"))
                            .size(12.0)
                            .strong()
                            .color(theme::LABEL),
                    );
                    let on = m.on.get();
                    if widgets::dj_button(
                        ui,
                        "MIC",
                        vec2(46.0, 24.0),
                        ButtonStyle {
                            color: theme::PLAY,
                            active: on,
                            text_size: 12.0,
                        },
                    )
                    .on_hover_text(if ok {
                        tr("Mikrofon auf den Master (Pegel, EQ und Talkover: Einstellungen → Mixer)")
                    } else {
                        tr("Kein Eingang aktiv – Einstellungen → Eingänge")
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
                        vec2(52.0, 24.0),
                        ButtonStyle {
                            color: theme::CUE,
                            active: talk,
                            text_size: 12.0,
                        },
                    )
                    .on_hover_text(tr("Talkover: die Musik wird leiser, solange gesprochen wird"))
                    .clicked()
                    {
                        m.talk_on.set(!talk);
                    }
                    // Level (red when it clips).
                    let w = ui.available_width().clamp(30.0, 120.0);
                    let (r, _) = ui.allocate_exact_size(vec2(w, 12.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, theme::METER_BG);
                    ui.painter().rect_stroke(
                        r,
                        2.0,
                        Stroke::new(1.0_f32, theme::BORDER),
                        egui::StrokeKind::Inside,
                    );
                    let lvl = widgets::meter_fraction(m.level.get());
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(r.min, vec2(r.width() * lvl, r.height())),
                        2.0,
                        if m.clip.get() {
                            theme::METER_RED
                        } else {
                            theme::METER_GREEN
                        },
                    );
                });
            });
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
    ui.label(
        RichText::new(match app.cfg.timecode.mic_channel {
            Some(c) => tf!("Mikrofon-Eingang: {}", "Microphone input: {}", c + 1),
            None => tr("Mikrofon-Eingang: keiner (Einstellungen → Audio → Eingänge)").to_string(),
        })
        .color(theme::TEXT_DIM),
    );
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

/// What one pair of input channels is used for (the table in
/// Settings → Audio → Inputs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    Unused,
    Timecode(usize),
    Live(usize),
    MicLeft,
    MicRight,
}

fn use_of(tc: &core_audio::timecode::TimecodeConfig, pair: u32) -> Use {
    let first = pair * 2;
    for d in 0..core_audio::NUM_DECKS {
        if tc.channels[d] == Some(first) {
            return if tc.sources[d] == 1 {
                Use::Live(d)
            } else {
                Use::Timecode(d)
            };
        }
    }
    match tc.mic_channel {
        Some(c) if c == first => Use::MicLeft,
        Some(c) if c == first + 1 => Use::MicRight,
        _ => Use::Unused,
    }
}

/// Give a pair a new use (and take the old one of that pair and the old
/// pair of that deck away).
fn set_use(tc: &mut core_audio::timecode::TimecodeConfig, pair: u32, u: Use) {
    let first = pair * 2;
    for ch in tc.channels.iter_mut() {
        if *ch == Some(first) {
            *ch = None;
        }
    }
    if tc.mic_channel.is_some_and(|c| c == first || c == first + 1) {
        tc.mic_channel = None;
    }
    match u {
        Use::Unused => {}
        Use::Timecode(d) | Use::Live(d) => {
            tc.channels[d] = Some(first);
            tc.sources[d] = u32::from(matches!(u, Use::Live(_)));
        }
        Use::MicLeft => tc.mic_channel = Some(first),
        Use::MicRight => tc.mic_channel = Some(first + 1),
    }
}

fn use_label(u: Use) -> String {
    match u {
        Use::Unused => tr("nicht genutzt").to_string(),
        Use::Timecode(d) => format!("Timecode Deck {}", deck_letter(d)),
        Use::Live(d) => format!("Live Deck {}", deck_letter(d)),
        Use::MicLeft => tr("Mikrofon (linker Kanal)").to_string(),
        Use::MicRight => tr("Mikrofon (rechter Kanal)").to_string(),
    }
}

/// Settings → Audio → Inputs: which pair of input channels is a timecode
/// turntable, a live deck or the microphone.
pub fn inputs_section(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.add_space(10.0);
    ui.separator();
    ui.label(RichText::new(tr("Eingänge")).strong());
    ui.label(
        RichText::new(tr(
            "Welches Kanalpaar des Eingangsgeräts ist ein Timecode-Plattenspieler, ein Live-Deck oder \
             das Mikrofon? Das Gerät selbst wählst du unter Einstellungen → Timecode.",
        ))
        .color(theme::TEXT_DIM),
    );
    let mut tc = app.cfg.timecode.clone();
    ui.horizontal(|ui| {
        ui.checkbox(&mut tc.enabled, tr("Eingang lesen"));
        ui.label(
            RichText::new(
                tc.device
                    .clone()
                    .unwrap_or_else(|| tr("Standard-Eingang").into()),
            )
            .strong(),
        );
        if ui.button(tr("Gerät wählen …")).clicked() {
            app.settings.page = super::settings::Page::Inputs;
        }
    });
    let max_ch = app
        .settings
        .tc_devices
        .iter()
        .find(|d| Some(&d.name) == tc.device.as_ref())
        .or_else(|| app.settings.tc_devices.iter().find(|d| d.is_default))
        .map(|d| d.max_channels as u32)
        .unwrap_or(4)
        .max(2);
    egui::Grid::new("inputs_table")
        .num_columns(2)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            ui.label(RichText::new(tr("Kanalpaar")).color(theme::TEXT_DIM));
            ui.label(RichText::new(tr("Verwendung")).color(theme::TEXT_DIM));
            ui.end_row();
            for pair in 0..max_ch / 2 {
                ui.label(format!("{}/{}", pair * 2 + 1, pair * 2 + 2));
                let cur = use_of(&tc, pair);
                egui::ComboBox::from_id_salt(("input_use", pair))
                    .width(220.0)
                    .selected_text(use_label(cur))
                    .show_ui(ui, |ui| {
                        let mut options = vec![Use::Unused];
                        options.extend((0..core_audio::NUM_DECKS).map(Use::Timecode));
                        options.extend((0..core_audio::NUM_DECKS).map(Use::Live));
                        options.extend([Use::MicLeft, Use::MicRight]);
                        for o in options {
                            if ui.selectable_label(cur == o, use_label(o)).clicked() {
                                set_use(&mut tc, pair, o);
                            }
                        }
                    });
                ui.end_row();
            }
        });
    ui.label(
        RichText::new(tr(
            "Ein Deck mit „Live“ startet als Live-Deck, sobald der Eingang läuft; die Tasten VINYL und LIVE am Deck \
             schalten jederzeit um.",
        ))
        .color(theme::TEXT_DIM),
    );
    if tc != app.cfg.timecode {
        let restart = tc.channels != app.cfg.timecode.channels
            || tc.mic_channel != app.cfg.timecode.mic_channel
            || tc.enabled != app.cfg.timecode.enabled;
        app.cfg.timecode = tc;
        if restart {
            app.restart_timecode();
        }
        if !app.demo_mode {
            app.cfg.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_audio::timecode::TimecodeConfig;

    #[test]
    fn a_pair_has_one_use_and_a_deck_one_pair() {
        let mut tc = TimecodeConfig::default();
        assert_eq!(use_of(&tc, 0), Use::Timecode(0));
        set_use(&mut tc, 2, Use::Live(0));
        assert_eq!(tc.channels[0], Some(4));
        assert_eq!(use_of(&tc, 2), Use::Live(0));
        assert_eq!(
            use_of(&tc, 0),
            Use::Unused,
            "the old pair of the deck is free"
        );
        set_use(&mut tc, 3, Use::MicRight);
        assert_eq!(tc.mic_channel, Some(7));
        assert_eq!(use_of(&tc, 3), Use::MicRight);
        // Taking the pair over for a deck frees the microphone.
        set_use(&mut tc, 3, Use::Timecode(3));
        assert_eq!(tc.mic_channel, None);
        assert_eq!(use_of(&tc, 3), Use::Timecode(3));
    }
}
