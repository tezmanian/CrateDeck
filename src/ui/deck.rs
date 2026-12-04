//! Deck panel: track info, overview, transport, pitch, hot cues, loops.

use eframe::egui::{
    self, pos2, vec2, Align, Align2, FontId, Layout, Rect, RichText, Sense, Stroke, StrokeKind,
};

use core_audio::{Command, NUM_DECKS};

use super::widgets::{self, ButtonStyle, Icon};
use super::{theme, waveform};
use crate::app::RustDeckApp;
use crate::control::{Ctl, LOOP_SIZES};
use crate::shortcuts::{deck_letter, Action, DeckAction};

/// Press/release tracking for momentary buttons.
fn momentary(resp: &egui::Response, held: &mut bool) -> Option<bool> {
    let down = resp.is_pointer_button_down_on();
    if down && !*held {
        *held = true;
        Some(true)
    } else if !down && *held {
        *held = false;
        Some(false)
    } else {
        None
    }
}

/// Format loop sizes like "1/4" or "8".
pub fn beats_label(b: f64) -> String {
    if b >= 1.0 {
        format!("{}", b as u32)
    } else {
        format!("1/{}", (1.0 / b).round() as u32)
    }
}

/// Draw one deck.
pub fn deck_panel(app: &mut RustDeckApp, ui: &mut egui::Ui, d: usize, ctx: &egui::Context) {
    let sh = app.engine.shared.clone();
    let st = &sh.deck_status[d];
    let p = &sh.decks[d];
    let color = theme::deck_color(d);
    let ctl: Ctl = app.ctl.clone();
    let frame = egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .corner_radius(6)
        .inner_margin(egui::Margin::same(8));
    let inner = frame.show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        let loaded = app.decks[d].loaded.clone();
        let other_key = (0..NUM_DECKS)
            .filter(|&o| o != d)
            .find_map(|o| app.decks[o].loaded.as_ref().map(|l| l.key.clone()));
        // ---- header ---------------------------------------------------------
        ui.horizontal(|ui| {
            let (badge, _) = ui.allocate_exact_size(vec2(26.0, 38.0), Sense::hover());
            ui.painter().rect_filled(badge, 4.0, color);
            ui.painter().text(
                badge.center(),
                Align2::CENTER_CENTER,
                deck_letter(d),
                FontId::proportional(20.0),
                theme::BG,
            );
            let right_w = 150.0;
            let text_w = (ui.available_width() - right_w).max(60.0);
            ui.allocate_ui_with_layout(vec2(text_w, 38.0), Layout::top_down(Align::Min), |ui| {
                match &loaded {
                    Some(t) => {
                        ui.add(
                            egui::Label::new(RichText::new(&t.title).size(16.0).strong())
                                .truncate(),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(&t.artist).size(12.5).color(theme::TEXT_DIM),
                            )
                            .truncate(),
                        );
                    }
                    None => {
                        let msg = app.decks[d]
                            .loading
                            .clone()
                            .map(|l| format!("Lade {l} …"))
                            .unwrap_or_else(|| "Kein Track geladen".into());
                        ui.label(RichText::new(msg).size(15.0).color(theme::TEXT_DIM));
                        ui.label(
                            RichText::new(
                                "Track hierher ziehen oder Doppelklick in der Bibliothek",
                            )
                            .size(11.0)
                            .color(theme::TEXT_DIM),
                        );
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let bpm = st.bpm.get();
                let tempo = (st.tempo.get() - 1.0) * 100.0;
                ui.vertical(|ui| {
                    ui.with_layout(Layout::top_down(Align::Max), |ui| {
                        let bpm_txt = if bpm > 0.0 {
                            format!("{bpm:.2}")
                        } else {
                            "—.—".into()
                        };
                        ui.label(
                            RichText::new(bpm_txt)
                                .size(22.0)
                                .strong()
                                .monospace()
                                .color(if st.sync.get() { color } else { theme::TEXT }),
                        );
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{tempo:+.2}%"))
                                    .size(11.5)
                                    .monospace()
                                    .color(theme::TEXT_DIM),
                            );
                            if let Some(t) = &loaded {
                                if !t.key.is_empty() {
                                    let kc = super::key_color(&t.key, other_key.as_deref());
                                    let txt = super::key_text(&t.key, app.cfg.camelot);
                                    egui::Frame::new()
                                        .fill(kc.gamma_multiply(0.18))
                                        .stroke(Stroke::new(1.0_f32, kc))
                                        .corner_radius(3)
                                        .inner_margin(egui::Margin::symmetric(5, 0))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(txt).size(12.0).strong().color(kc),
                                            )
                                        })
                                        .response
                                        .on_hover_text(
                                            "Tonart – grün: harmonisch passend zum anderen Deck",
                                        );
                                }
                            }
                        });
                    });
                });
            });
        });
        ui.add_space(2.0);
        // ---- overview -------------------------------------------------------
        let mut wst = waveform::WaveState::from_status(st);
        wst.pos = app.decks[d].disp_pos;
        let colors = app.hot_colors[d];
        if let Some(s) = waveform::overview(
            ui,
            44.0,
            d,
            loaded.as_ref(),
            &wst,
            &colors,
            app.cfg.waveform_style,
        ) {
            app.engine.send(Command::Seek {
                deck: d,
                seconds: s,
            });
        }
        // ---- time + beat indicator -----------------------------------------
        ui.horizontal(|ui| {
            let pos = app.decks[d].disp_pos;
            let dur = st.duration.get();
            ui.label(
                RichText::new(widgets::format_time(pos))
                    .size(15.0)
                    .monospace()
                    .strong(),
            );
            let remaining = dur - pos;
            let warn = loaded.is_some() && remaining < 30.0 && st.playing.get();
            // Steady colour instead of blinking: easier on the eyes.
            let blink = warn;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("-{}", widgets::format_time(remaining)))
                        .size(15.0)
                        .monospace()
                        .strong()
                        .color(if blink { theme::RED } else { theme::TEXT_DIM }),
                );
                // Beat counter (position in the bar).
                // Calm display: the bar fills up beat by beat (no flashing
                // single light) and a steady "bar.beat" number next to it.
                let beat_no = loaded.as_ref().and_then(|t| {
                    if t.bpm > 0.0 {
                        let beat = 60.0 / t.bpm;
                        Some(((pos - t.grid_offset) / beat).floor() as i64)
                    } else {
                        None
                    }
                });
                let (r, _) = ui.allocate_exact_size(vec2(4.0 * 16.0, 8.0), Sense::hover());
                let in_bar = beat_no.map(|b| b.rem_euclid(4) as usize);
                for i in 0..4 {
                    let br = Rect::from_min_size(
                        pos2(r.left() + i as f32 * 16.0, r.top()),
                        vec2(13.0, 6.0),
                    );
                    let fill = match in_bar {
                        Some(cur) if i < cur => color.gamma_multiply(0.45),
                        Some(cur) if i == cur => color,
                        _ => theme::TRACK,
                    };
                    ui.painter().rect_filled(br, 2.0, fill);
                }
                if let Some(b) = beat_no.filter(|b| *b >= 0) {
                    ui.label(
                        RichText::new(format!("{:>3}.{}", b / 4 + 1, b % 4 + 1))
                            .size(12.0)
                            .monospace()
                            .color(theme::TEXT_DIM),
                    );
                }
                if st.leader.get() {
                    ui.label(RichText::new("MASTER").size(10.5).strong().color(color));
                }
            });
        });
        ui.add_space(2.0);
        // ---- main area: controls + pitch -----------------------------------
        let avail = ui.available_size();
        let pitch_w = 74.0;
        ui.horizontal_top(|ui| {
            if d == 0 {
                pitch_column(app, ui, d, pitch_w, avail.y);
            }
            let controls_w =
                (ui.available_width() - if d == 0 { 0.0 } else { pitch_w + 8.0 }).max(180.0);
            ui.allocate_ui_with_layout(
                vec2(controls_w, avail.y),
                Layout::top_down(Align::Min),
                |ui| {
                    controls(app, ui, d, &ctl, ctx);
                },
            );
            if d != 0 {
                pitch_column(app, ui, d, pitch_w, avail.y);
            }
        });
        let _ = p;
    });
    // The whole deck is a drop target for library tracks.
    if let Some(id) = inner.response.dnd_release_payload::<library::TrackId>() {
        app.load_track(d, *id, ctx);
    }
    if egui::DragAndDrop::has_payload_of_type::<library::TrackId>(ctx)
        && inner.response.contains_pointer()
    {
        ui.painter().rect_stroke(
            inner.response.rect,
            6.0,
            Stroke::new(2.0_f32, color),
            StrokeKind::Inside,
        );
    }
}

fn controls(app: &mut RustDeckApp, ui: &mut egui::Ui, d: usize, ctl: &Ctl, ctx: &egui::Context) {
    let sh = app.engine.shared.clone();
    let st = &sh.deck_status[d];
    let p = &sh.decks[d];
    let color = theme::deck_color(d);
    let w = ui.available_width();
    // Transport.
    ui.horizontal(|ui| {
        let bw = ((w - 3.0 * 6.0) / 4.0).clamp(54.0, 96.0);
        let cue = widgets::transport_button(
            ui,
            Icon::Cue,
            vec2(bw, 46.0),
            ButtonStyle {
                color: theme::CUE,
                active: app.decks[d].cue_mouse,
                text_size: 14.0,
            },
            false,
        );
        if let Some(pressed) = momentary(&cue, &mut app.decks[d].cue_mouse) {
            ctl.perform(Action::Deck(d, DeckAction::Cue), pressed);
        }
        let playing = st.playing.get();
        let play = widgets::transport_button(
            ui,
            Icon::PlayPause,
            vec2(bw, 46.0),
            ButtonStyle {
                color: theme::PLAY,
                active: playing,
                text_size: 14.0,
            },
            playing,
        );
        if play.clicked() {
            ctl.perform(Action::Deck(d, DeckAction::Play), true);
        }
        ui.vertical(|ui| {
            let sync = st.sync.get();
            if widgets::dj_button(
                ui,
                "SYNC",
                vec2(bw, 21.0),
                ButtonStyle {
                    color,
                    active: sync,
                    text_size: 12.0,
                },
            )
            .on_hover_text("Tempo und Phase an das andere Deck angleichen")
            .clicked()
            {
                app.engine.send(Command::SetSync { deck: d, on: !sync });
            }
            let kl = p.keylock.get();
            if widgets::dj_button(
                ui,
                "KEYLOCK",
                vec2(bw, 21.0),
                ButtonStyle {
                    color: theme::CUE,
                    active: kl,
                    text_size: 11.0,
                },
            )
            .on_hover_text("Tonhöhe bei Tempoänderung beibehalten")
            .clicked()
            {
                p.keylock.toggle();
            }
        });
        ui.vertical(|ui| {
            let pfl = p.pfl.get();
            if widgets::dj_button(
                ui,
                "🎧 CUE",
                vec2(bw, 21.0),
                ButtonStyle {
                    color: theme::CUE,
                    active: pfl,
                    text_size: 11.0,
                },
            )
            .on_hover_text("Im Kopfhörer vorhören")
            .clicked()
            {
                p.pfl.toggle();
            }
            if widgets::dj_button(
                ui,
                "⏏ EJECT",
                vec2(bw, 21.0),
                ButtonStyle {
                    color: theme::TEXT_DIM,
                    active: false,
                    text_size: 11.0,
                },
            )
            .clicked()
            {
                if st.playing.get() {
                    app.set_status("Deck spielt – zum Auswerfen erst stoppen", true);
                } else {
                    app.engine.send(Command::Eject(d));
                    app.decks[d].loaded = None;
                }
            }
        });
    });
    ui.add_space(4.0);
    // Hot cues: 2 rows × 4 pads.
    widgets::caption(ui, "HOT CUES  (Rechtsklick löscht)");
    let pad_w = ((w - 3.0 * 6.0) / 4.0).max(30.0);
    for row in 0..2 {
        ui.horizontal(|ui| {
            for col in 0..4 {
                let i = row * 4 + col;
                let set = st.hot_cues[i].get() >= 0.0;
                let c = app.hot_colors[d][i];
                let (rect, resp) = ui.allocate_exact_size(vec2(pad_w, 26.0), Sense::click());
                let painter = ui.painter();
                if set {
                    painter.rect_filled(
                        rect,
                        4.0,
                        if resp.hovered() {
                            c
                        } else {
                            c.gamma_multiply(0.85)
                        },
                    );
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        format!("{}", i + 1),
                        FontId::proportional(13.0),
                        theme::BG,
                    );
                } else {
                    painter.rect_filled(
                        rect,
                        4.0,
                        if resp.hovered() {
                            theme::BUTTON_HOVER
                        } else {
                            theme::BUTTON
                        },
                    );
                    painter.rect_stroke(
                        rect,
                        4.0,
                        Stroke::new(1.0_f32, c.gamma_multiply(0.5)),
                        StrokeKind::Inside,
                    );
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        format!("{}", i + 1),
                        FontId::proportional(12.0),
                        c.gamma_multiply(0.7),
                    );
                }
                let shift = ui.input(|inp| inp.modifiers.shift);
                if resp.secondary_clicked() || (resp.clicked() && shift) {
                    app.engine.send(Command::DeleteHotCue { deck: d, index: i });
                } else if resp.clicked() {
                    app.engine.send(Command::HotCue { deck: d, index: i });
                }
            }
        });
    }
    ui.add_space(4.0);
    // Loops.
    widgets::caption(ui, "LOOP");
    let loop_active = st.loop_active.get();
    let beats = ctl.state.loop_beats[d].get();
    ui.horizontal(|ui| {
        let small = vec2(26.0, 24.0);
        if widgets::dj_button(
            ui,
            "◀",
            small,
            ButtonStyle {
                color: theme::LOOP,
                active: false,
                text_size: 11.0,
            },
        )
        .clicked()
        {
            ctl.perform(Action::Deck(d, DeckAction::LoopHalve), true);
        }
        let (r, _) = ui.allocate_exact_size(vec2(38.0, 24.0), Sense::hover());
        ui.painter().rect_filled(r, 3.0, theme::WAVE_BG);
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            beats_label(beats),
            FontId::monospace(13.0),
            theme::LOOP,
        );
        if widgets::dj_button(
            ui,
            "▶",
            small,
            ButtonStyle {
                color: theme::LOOP,
                active: false,
                text_size: 11.0,
            },
        )
        .clicked()
        {
            ctl.perform(Action::Deck(d, DeckAction::LoopDouble), true);
        }
        if widgets::dj_button(
            ui,
            "AUTO",
            vec2(48.0, 24.0),
            ButtonStyle {
                color: theme::LOOP,
                active: loop_active,
                text_size: 12.0,
            },
        )
        .on_hover_text("Auto-Loop mit der gewählten Länge (1/32 – 32 Beats)")
        .clicked()
        {
            ctl.perform(Action::Deck(d, DeckAction::AutoLoop), true);
        }
        for (label, a) in [
            ("IN", DeckAction::LoopIn),
            ("OUT", DeckAction::LoopOut),
            ("RELOOP", DeckAction::Reloop),
        ] {
            let wdt = if label == "RELOOP" { 56.0 } else { 34.0 };
            if widgets::dj_button(
                ui,
                label,
                vec2(wdt, 24.0),
                ButtonStyle {
                    color: theme::LOOP,
                    active: false,
                    text_size: 11.0,
                },
            )
            .clicked()
            {
                ctl.perform(Action::Deck(d, a), true);
            }
        }
    });
    // Beat jump.
    ui.horizontal(|ui| {
        let jb = ctl.state.jump_beats[d].get();
        if widgets::dj_button(
            ui,
            "◀◀",
            vec2(40.0, 24.0),
            ButtonStyle {
                color: theme::TEXT,
                active: false,
                text_size: 11.0,
            },
        )
        .on_hover_text("Beat Jump zurück")
        .clicked()
        {
            ctl.perform(Action::Deck(d, DeckAction::JumpBack), true);
        }
        egui::ComboBox::from_id_salt(("jump", d))
            .width(64.0)
            .selected_text(format!("{} Beats", beats_label(jb)))
            .show_ui(ui, |ui| {
                for b in [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0] {
                    if ui
                        .selectable_label(
                            (jb - b).abs() < 1e-9,
                            format!("{} Beats", beats_label(b)),
                        )
                        .clicked()
                    {
                        ctl.state.jump_beats[d].set(b);
                    }
                }
            });
        if widgets::dj_button(
            ui,
            "▶▶",
            vec2(40.0, 24.0),
            ButtonStyle {
                color: theme::TEXT,
                active: false,
                text_size: 11.0,
            },
        )
        .on_hover_text("Beat Jump vor")
        .clicked()
        {
            ctl.perform(Action::Deck(d, DeckAction::JumpFwd), true);
        }
        ui.add_space(6.0);
        egui::ComboBox::from_id_salt(("loopsize", d))
            .width(56.0)
            .selected_text(beats_label(beats))
            .show_ui(ui, |ui| {
                for b in LOOP_SIZES {
                    if ui
                        .selectable_label((beats - b).abs() < 1e-9, beats_label(b))
                        .clicked()
                    {
                        ctl.state.loop_beats[d].set(b);
                    }
                }
            })
            .response
            .on_hover_text("Auto-Loop-Länge in Beats");
    });
    stems_row(app, ui, d);
    let _ = ctx;
}

fn pitch_column(app: &mut RustDeckApp, ui: &mut egui::Ui, d: usize, w: f32, h: f32) {
    let sh = app.engine.shared.clone();
    let p = &sh.decks[d];
    let st = &sh.deck_status[d];
    let color = theme::deck_color(d);
    ui.allocate_ui_with_layout(vec2(w, h), Layout::top_down(Align::Center), |ui| {
        // Timecode vinyl on/off for this deck.
        let vinyl = p.vinyl.get();
        let tc_on = app.engine.timecode_input().is_some();
        let q = p.vinyl_signal.get();
        let vinyl_btn = widgets::dj_button(
            ui,
            "VINYL",
            vec2(w - 4.0, 20.0),
            ButtonStyle {
                color: theme::LOOP,
                active: vinyl,
                text_size: 11.0,
            },
        )
        .on_hover_text(if tc_on {
            format!(
                "Timecode-Vinyl steuert dieses Deck (Signal {:.0} %)",
                q * 100.0
            )
        } else {
            "Timecode-Vinyl: zuerst unter Einstellungen → Timecode einrichten".to_string()
        });
        if vinyl_btn.clicked() {
            if !vinyl && !tc_on {
                app.settings.open = true;
                app.settings.tab = 1;
            } else {
                p.vinyl.set(!vinyl);
                if vinyl {
                    // Back to the pitch fader: stop like a released record.
                    app.engine.send(Command::Pause(d));
                } else {
                    app.engine.send(Command::SetSync { deck: d, on: false });
                }
            }
        }
        if vinyl {
            // Signal quality strip under the button.
            let (r, _) = ui.allocate_exact_size(vec2(w - 4.0, 3.0), egui::Sense::hover());
            let col = if q > 0.6 {
                theme::PLAY
            } else if q > 0.25 {
                theme::CUE
            } else {
                theme::RED
            };
            ui.painter().rect_filled(r, 1.0, theme::TRACK);
            ui.painter().rect_filled(
                Rect::from_min_size(r.min, vec2(r.width() * q, r.height())),
                1.0,
                col,
            );
        }
        // Range selector.
        let range = p.pitch_range.get();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (r, label) in [(0.08f32, "8"), (0.16, "16"), (0.5, "50")] {
                let on = (range - r).abs() < 1e-4;
                if widgets::dj_button(
                    ui,
                    label,
                    vec2((w - 6.0) / 3.0, 18.0),
                    ButtonStyle {
                        color,
                        active: on,
                        text_size: 10.5,
                    },
                )
                .on_hover_text(format!("Pitch-Bereich ±{label} %"))
                .clicked()
                {
                    // Keep the tempo when switching ranges.
                    let tempo = p.pitch.get() * range;
                    p.pitch_range.set(r);
                    p.pitch.set((tempo / r).clamp(-1.0, 1.0));
                }
            }
        });
        let pct = (st.tempo.get() - 1.0) * 100.0;
        ui.label(
            RichText::new(format!("{pct:+.2}%"))
                .size(12.0)
                .monospace()
                .color(if pct.abs() < 0.005 {
                    theme::TEXT_DIM
                } else {
                    color
                }),
        );
        let fader_h = (h - 128.0).clamp(70.0, 240.0);
        // Fader: top = slower (−), bottom = faster (+), like a turntable.
        let mut v = 0.5 - p.pitch.get() * 0.5;
        let resp = widgets::vfader(ui, &mut v, 0.5, vec2(40.0, fader_h), color, true)
            .on_hover_text("Tempo (Doppelklick = 0 %, Shift = fein)");
        if resp.changed() && !vinyl {
            if st.sync.get() {
                app.engine.send(Command::SetSync { deck: d, on: false });
            }
            p.pitch.set(((0.5 - v) * 2.0).clamp(-1.0, 1.0));
        }
        // Bend (nudge) buttons.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let down = widgets::dj_button(
                ui,
                "−",
                vec2((w - 4.0) / 2.0, 22.0),
                ButtonStyle {
                    color: theme::TEXT,
                    active: app.decks[d].bend_mouse[0],
                    text_size: 14.0,
                },
            )
            .on_hover_text("Pitch Bend: kurz langsamer");
            if let Some(pr) = momentary(&down, &mut app.decks[d].bend_mouse[0]) {
                app.ctl.perform(Action::Deck(d, DeckAction::BendDown), pr);
            }
            let up = widgets::dj_button(
                ui,
                "+",
                vec2((w - 4.0) / 2.0, 22.0),
                ButtonStyle {
                    color: theme::TEXT,
                    active: app.decks[d].bend_mouse[1],
                    text_size: 14.0,
                },
            )
            .on_hover_text("Pitch Bend: kurz schneller");
            if let Some(pr) = momentary(&up, &mut app.decks[d].bend_mouse[1]) {
                app.ctl.perform(Action::Deck(d, DeckAction::BendUp), pr);
            }
        });
    });
}

/// Stem pads: mute/unmute vocals, drums, bass and melody, plus the
/// "Acapella" and "Instrumental" presets.
fn stems_row(app: &mut RustDeckApp, ui: &mut egui::Ui, d: usize) {
    let sh = app.engine.shared.clone();
    let p = &sh.decks[d];
    let ready = sh.deck_status[d].stems_ready.get();
    ui.add_space(4.0);
    let progress = app.decks[d].stem_progress;
    let caption = match (ready, progress) {
        (true, _) => match &app.decks[d].stem_source {
            Some(s) => format!("STEMS  ({s})"),
            None => "STEMS".to_string(),
        },
        (false, Some(pr)) => format!("STEMS  – werden berechnet … {:.0} %", pr * 100.0),
        (false, None) if app.decks[d].loaded.is_some() && app.cfg.auto_stems => {
            "STEMS  – warten …".to_string()
        }
        _ => "STEMS".to_string(),
    };
    widgets::caption(ui, &caption);
    let w = ui.available_width();
    let gains: [f32; 4] = std::array::from_fn(|i| p.stems[i].get());
    let on = |g: f32| g > 0.5;
    let names = ["VOCALS", "DRUMS", "BASS", "MELODIE"];
    let colors = [
        egui::Color32::from_rgb(236, 92, 160),
        egui::Color32::from_rgb(250, 190, 60),
        egui::Color32::from_rgb(80, 150, 255),
        egui::Color32::from_rgb(110, 220, 150),
    ];
    let pad_w = ((w - 5.0 * 4.0) / 6.0).max(36.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_enabled_ui(ready, |ui| {
            for i in 0..4 {
                let r = widgets::dj_button(
                    ui,
                    names[i],
                    vec2(pad_w, 24.0),
                    ButtonStyle {
                        color: colors[i],
                        active: ready && on(gains[i]),
                        text_size: 10.5,
                    },
                )
                .on_hover_text("Stem ein-/ausschalten");
                if r.clicked() {
                    p.stems[i].set(if on(gains[i]) { 0.0 } else { 1.0 });
                }
            }
            let acapella = [1.0, 0.0, 0.0, 0.0];
            let instrumental = [0.0, 1.0, 1.0, 1.0];
            for (label, preset) in [("ACAPELLA", acapella), ("INSTR.", instrumental)] {
                let active = ready && gains == preset;
                let r = widgets::dj_button(
                    ui,
                    label,
                    vec2(pad_w, 24.0),
                    ButtonStyle {
                        color: theme::TEXT,
                        active,
                        text_size: 10.5,
                    },
                );
                if r.clicked() {
                    let target = if active { [1.0; 4] } else { preset };
                    for (i, g) in target.iter().enumerate() {
                        p.stems[i].set(*g);
                    }
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loop_labels() {
        assert_eq!(beats_label(0.25), "1/4");
        assert_eq!(beats_label(1.0 / 32.0), "1/32");
        assert_eq!(beats_label(16.0), "16");
    }

    #[test]
    fn hot_cue_count_matches_engine() {
        assert_eq!(core_audio::HOT_CUES, 8);
    }
}
