//! Automix in the interface: the list view in the library, the header
//! badge and the transition bar over the waveforms.

use core_audio::automix::TransitionKind;
use eframe::egui::{self, vec2, Align, Align2, Color32, FontId, Layout, RichText, Sense, Stroke};
use library::TrackId;

use super::theme;
use super::widgets::{self, ButtonStyle};
use crate::app::CrateDeckApp;
use crate::automix::{kind_label, EndMode, RunState, LENGTHS};
use crate::i18n::tr;
use crate::shortcuts::deck_letter;

/// Colour of Automix (badges, markers, progress).
pub const AUTOMIX: Color32 = Color32::from_rgb(45, 212, 191);
/// Colour of a paused Automix.
pub const PAUSED: Color32 = Color32::from_rgb(255, 170, 60);

/// Drag payload for reordering the queue.
#[derive(Debug, Clone, Copy)]
struct QueueRow(usize);

fn small(color: Color32, active: bool) -> ButtonStyle {
    ButtonStyle {
        color,
        active,
        text_size: 11.0,
    }
}

/// Header: AUTOMIX badge with its state (right-to-left layout).
pub fn header(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let badge = app.automix_badge();
    let (text, color, active) = match (&app.automix.state, &badge) {
        (RunState::Off, _) => ("AUTOMIX".to_string(), theme::TEXT_DIM, false),
        (RunState::Paused, _) => ("AUTOMIX ⏸".to_string(), PAUSED, true),
        (RunState::Running, Some((_, Some(p)))) => {
            (format!("AUTOMIX {:.0} %", p * 100.0), AUTOMIX, true)
        }
        (RunState::Running, _) => ("AUTOMIX ▶".to_string(), AUTOMIX, true),
    };
    let hint = match &badge {
        Some((s, _)) => tf!(
            "Automix: {} – Klick: Start/Pause",
            "Automix: {} – click: start/pause",
            s
        ),
        None => tr("Automix starten (Liste in der Bibliothek)").to_string(),
    };
    let r =
        widgets::dj_button(ui, &text, vec2(104.0, 22.0), small(color, active)).on_hover_text(hint);
    if r.clicked() {
        app.automix_toggle();
    }
    if r.secondary_clicked() {
        app.automix.show = true;
        app.samples.show = false;
    }
    if app.automix.state == RunState::Paused {
        ui.add_space(4.0);
        if widgets::dj_button(
            ui,
            tr("Beenden"),
            vec2(64.0, 22.0),
            small(theme::TEXT, false),
        )
        .clicked()
        {
            app.automix_stop();
        }
        if widgets::dj_button(
            ui,
            tr("Fortsetzen"),
            vec2(80.0, 22.0),
            small(AUTOMIX, false),
        )
        .clicked()
        {
            app.automix_start();
        }
        ui.label(
            RichText::new(tr("Automix pausiert – übernehmen?"))
                .size(11.5)
                .color(PAUSED),
        );
    }
}

/// Thin transition bar over a waveform of an Automix deck.
pub fn wave_progress(app: &CrateDeckApp, ui: &egui::Ui, rect: egui::Rect, d: usize) {
    let Some((o, i, p)) = app.automix_progress() else {
        return;
    };
    if d != o && d != i {
        return;
    }
    let bar = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.bottom() - 3.0),
        vec2(rect.width(), 3.0),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(bar, 0.0, theme::BG.gamma_multiply(0.8));
    let done = egui::Rect::from_min_size(bar.min, vec2(bar.width() * p, bar.height()));
    painter.rect_filled(done, 0.0, AUTOMIX);
    let label = if d == o {
        tf!(
            "AUTOMIX → {} {:.0} %",
            "AUTOMIX → {} {:.0} %",
            deck_letter(i),
            p * 100.0
        )
    } else {
        tf!(
            "AUTOMIX ← {} {:.0} %",
            "AUTOMIX ← {} {:.0} %",
            deck_letter(o),
            p * 100.0
        )
    };
    painter.text(
        egui::pos2(rect.left() + 26.0, rect.bottom() - 5.0),
        Align2::LEFT_BOTTOM,
        label,
        FontId::proportional(10.0),
        AUTOMIX,
    );
}

/// Sidebar entry "Automix (n)"; tracks can be dropped on it.
pub fn sidebar_entry(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let n = app.automix.queue.len();
    let resp = ui
        .add_sized(
            vec2(ui.available_width(), 20.0),
            egui::SelectableLabel::new(
                app.automix.show,
                tf!("🔀 Automix ({n})", "🔀 Automix ({n})"),
            ),
        )
        .on_hover_text(tr("Automix-Liste: Tracks hierher ziehen"));
    if resp.clicked() {
        app.automix.show = true;
        app.samples.show = false;
    }
    if egui::DragAndDrop::has_payload_of_type::<TrackId>(ui.ctx()) && resp.contains_pointer() {
        ui.painter().rect_stroke(
            resp.rect,
            3.0,
            Stroke::new(1.5_f32, AUTOMIX),
            egui::StrokeKind::Inside,
        );
    }
    if let Some(t) = resp.dnd_release_payload::<TrackId>() {
        app.automix_add(&[*t], false);
        app.set_status(tr("Zur Automix-Liste hinzugefügt"), false);
    }
}

/// The Automix view in place of the track table.
pub fn automix_view(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    controls(app, ui);
    ui.add_space(3.0);
    settings_row(app, ui);
    ui.add_space(4.0);
    queue_table(app, ui);
}

fn controls(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (label, color, active) = match app.automix.state {
            RunState::Off => (format!("▶ {}", tr("START")), AUTOMIX, false),
            RunState::Running => (format!("⏸ {}", tr("PAUSE")), AUTOMIX, true),
            RunState::Paused => (format!("▶ {}", tr("FORTSETZEN")), PAUSED, true),
        };
        if widgets::dj_button(ui, &label, vec2(110.0, 22.0), small(color, active))
            .on_hover_text(tr("Automix starten, pausieren oder fortsetzen"))
            .clicked()
        {
            app.automix_toggle();
        }
        let running = app.automix.state == RunState::Running;
        if widgets::dj_button(
            ui,
            &format!("⏭ {}", tr("ÜBERGANG JETZT")),
            vec2(130.0, 22.0),
            small(theme::TEXT, false),
        )
        .on_hover_text(tr(
            "Sofort zum nächsten Track überblenden (ab dem nächsten Takt)",
        ))
        .clicked()
            && running
        {
            if let Err(e) = app.automix_skip() {
                app.set_status(e, true);
            }
        }
        if widgets::dj_button(
            ui,
            &format!("↻ {}", tr("ANDERER TRACK")),
            vec2(124.0, 22.0),
            small(theme::TEXT, false),
        )
        .on_hover_text(tr(
            "Nächsten Track neu wählen (der bisherige kommt ans Ende der Liste)",
        ))
        .clicked()
        {
            if let Err(e) = app.automix_reselect() {
                app.set_status(e, true);
            }
        }
        if widgets::dj_button(
            ui,
            &format!("■ {}", tr("BEENDEN")),
            vec2(90.0, 22.0),
            small(theme::TEXT_DIM, false),
        )
        .on_hover_text(tr("Automix beenden – die Decks spielen weiter"))
        .clicked()
            && app.automix.state != RunState::Off
        {
            app.automix_stop();
        }
        ui.add_space(8.0);
        let text = match app.automix.state {
            RunState::Off => tr("Aus").to_string(),
            RunState::Paused => match &app.automix.pause_reason {
                Some(r) => tf!("Pausiert ({}) – übernehmen?", "Paused ({}) – take over?", r),
                None => tr("Pausiert").to_string(),
            },
            RunState::Running => match app.automix_progress() {
                Some((o, i, p)) => tf!(
                    "Übergang {} → {}: {:.0} %",
                    "Transition {} → {}: {:.0} %",
                    deck_letter(o),
                    deck_letter(i),
                    p * 100.0
                ),
                None => match app.automix_remaining() {
                    Some(s) => tf!(
                        "Läuft – nächster Übergang in {}",
                        "Running – next transition in {}",
                        widgets::format_duration(s)
                    ),
                    None => tr("Läuft").to_string(),
                },
            },
        };
        let color = match app.automix.state {
            RunState::Paused => PAUSED,
            RunState::Running => AUTOMIX,
            RunState::Off => theme::TEXT_DIM,
        };
        ui.label(RichText::new(text).size(12.0).color(color));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .small_button(tr("Liste leeren"))
                .on_hover_text(tr("Alle Tracks aus der Automix-Liste entfernen"))
                .clicked()
            {
                app.automix.queue.clear();
                app.automix.dirty = true;
            }
        });
    });
}

fn settings_row(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let before = app.cfg.automix.clone();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let c = &mut app.cfg.automix;
        ui.label(RichText::new(tr("Übergang:")).size(11.5).color(theme::TEXT_DIM));
        let kind = c.transition();
        egui::ComboBox::from_id_salt("automix_kind")
            .width(110.0)
            .selected_text(kind_label(kind))
            .show_ui(ui, |ui| {
                for k in TransitionKind::ALL {
                    if ui.selectable_label(k == kind, kind_label(k)).clicked() {
                        c.kind = k as u32;
                    }
                }
            });
        for b in LENGTHS {
            if ui
                .selectable_label(c.beats == b, format!("{b}"))
                .on_hover_text(tf!("Übergang über {} Beats", "Transition over {} beats", b))
                .clicked()
            {
                c.beats = b;
            }
        }
        ui.label(RichText::new(tr("Beats")).size(11.5).color(theme::TEXT_DIM));
        ui.separator();
        ui.label(RichText::new(tr("Tempo:")).size(11.5).color(theme::TEXT_DIM));
        egui::ComboBox::from_id_salt("automix_tempo")
            .width(120.0)
            .selected_text(if c.tempo_return {
                tr("zurückführen")
            } else {
                tr("beibehalten")
            })
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(c.tempo_return, tr("zurückführen"))
                    .on_hover_text(tr("Nach dem Übergang über einige Takte zum Originaltempo des neuen Tracks"))
                    .clicked()
                {
                    c.tempo_return = true;
                }
                if ui
                    .selectable_label(!c.tempo_return, tr("beibehalten"))
                    .clicked()
                {
                    c.tempo_return = false;
                }
            });
        ui.add(
            egui::DragValue::new(&mut c.tempo_limit)
                .range(0.0..=20.0)
                .speed(0.1)
                .prefix("± ")
                .suffix(" %"),
        )
        .on_hover_text(tr("Größter Tempounterschied, der noch angeglichen wird – darüber ein kurzer Crossfade ohne Sync"));
        ui.checkbox(&mut c.echo_out, tr("Echo-Out"))
            .on_hover_text(tr("Am Ende des alten Tracks ein Echo über FX 1"));
        ui.separator();
        ui.label(RichText::new(tr("Am Ende:")).size(11.5).color(theme::TEXT_DIM));
        egui::ComboBox::from_id_salt("automix_end")
            .width(170.0)
            .selected_text(c.end_mode.label())
            .show_ui(ui, |ui| {
                for m in EndMode::ALL {
                    if ui.selectable_label(c.end_mode == m, m.label()).clicked() {
                        c.end_mode = m;
                    }
                }
            });
    });
    if app.cfg.decks() == 4 {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr("Decks:"))
                    .size(11.5)
                    .color(theme::TEXT_DIM),
            );
            let off = app.automix.state == RunState::Off;
            ui.add_enabled_ui(off, |ui| {
                let c = &mut app.cfg.automix;
                if ui.selectable_label(!c.use_cd, "A / B").clicked() {
                    c.use_cd = false;
                }
                if ui
                    .selectable_label(c.use_cd, "C / D")
                    .on_hover_text(tr("Automix auf C/D – A und B bleiben frei"))
                    .clicked()
                {
                    c.use_cd = true;
                }
            })
            .response
            .on_disabled_hover_text(tr("Nur änderbar, solange Automix aus ist"));
        });
    }
    if app.cfg.automix != before {
        app.automix_apply_settings();
        if !app.demo_mode {
            app.cfg.save();
        }
    }
}

/// Column widths: #, title, artist, BPM, key, length, remove.
fn columns(w: f32) -> [f32; 7] {
    let fixed = 34.0 + 64.0 + 56.0 + 60.0 + 26.0;
    let flex = (w - fixed).max(120.0);
    [34.0, flex * 0.58, flex * 0.42, 64.0, 56.0, 60.0, 26.0]
}

fn row_text(ui: &egui::Ui, rect: egui::Rect, cols: &[f32; 7], cells: [(String, Color32); 6]) {
    let painter = ui.painter_at(rect);
    let mut x = rect.left() + 4.0;
    for (k, (t, c)) in cells.into_iter().enumerate() {
        let w = cols[k];
        let clip =
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), vec2(w - 6.0, rect.height()));
        painter.with_clip_rect(clip).text(
            egui::pos2(x, rect.center().y),
            Align2::LEFT_CENTER,
            t,
            if (3..=5).contains(&k) {
                FontId::monospace(12.0)
            } else {
                FontId::proportional(12.5)
            },
            c,
        );
        x += w;
    }
}

fn track_cells(app: &CrateDeckApp, idx: String, id: TrackId, dim: bool) -> [(String, Color32); 6] {
    let c = if dim { theme::TEXT_DIM } else { theme::TEXT };
    match app.library.get(id) {
        Some(t) => [
            (idx, theme::TEXT_DIM),
            (t.title.clone(), c),
            (t.artist.clone(), theme::TEXT_DIM),
            (
                if t.bpm > 0.0 {
                    format!("{:.1}", t.bpm)
                } else {
                    "–".into()
                },
                c,
            ),
            (
                super::key_text(&t.key, app.cfg.camelot),
                super::key_color(&t.key, None),
            ),
            (widgets::format_duration(t.duration), theme::TEXT_DIM),
        ],
        None => [
            (idx, theme::TEXT_DIM),
            (
                tr("(nicht mehr in der Bibliothek)").to_string(),
                theme::TEXT_DIM,
            ),
            (String::new(), c),
            (String::new(), c),
            (String::new(), c),
            (String::new(), c),
        ],
    }
}

fn queue_table(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let w = ui.available_width();
    let cols = columns(w);
    let row_h = 22.0;
    // Header.
    let (hr, _) = ui.allocate_exact_size(vec2(w, 18.0), Sense::hover());
    row_text(
        ui,
        hr,
        &cols,
        [
            ("#".into(), theme::TEXT_DIM),
            (tr("Titel").into(), theme::TEXT_DIM),
            (tr("Artist").into(), theme::TEXT_DIM),
            ("BPM".into(), theme::TEXT_DIM),
            (tr("Tonart").into(), theme::TEXT_DIM),
            (tr("Länge").into(), theme::TEXT_DIM),
        ],
    );
    let mut remove: Option<usize> = None;
    let mut moved: Option<(usize, usize)> = None;
    let mut dropped: Option<(TrackId, usize)> = None;
    egui::ScrollArea::vertical()
        .id_salt("automix_queue")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Now playing and next (not part of the queue).
            if let Some(cur) = app.automix.current {
                if let Some(id) = app.decks[cur].loaded.as_ref().map(|l| l.id) {
                    let (r, _) = ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, AUTOMIX.gamma_multiply(0.15));
                    let mut cells = track_cells(app, format!("▶{}", deck_letter(cur)), id, false);
                    if let Some(s) = app.automix_remaining() {
                        cells[5] = (format!("→ {}", widgets::format_duration(s)), AUTOMIX);
                    }
                    row_text(ui, r, &cols, cells);
                }
            }
            if let Some((d, id)) = app.automix.next_track() {
                let (r, _) = ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
                ui.painter().rect_filled(r, 2.0, theme::PANEL_HI);
                let tag = if app.automix.armed() { "→" } else { "…" };
                row_text(ui, r, &cols, track_cells(app, format!("{tag}{}", deck_letter(d)), id, false));
            }
            if app.automix.queue.is_empty() {
                ui.add_space(10.0);
                ui.label(
                    RichText::new(tr(
                        "Die Automix-Liste ist leer. Tracks hierher oder auf „Automix“ links ziehen, eine Playlist per Rechtsklick „Playlist an Automix senden“ oder bei einem Track „Als Nächstes spielen“ wählen.",
                    ))
                    .color(theme::TEXT_DIM),
                );
            }
            let n = app.automix.queue.len();
            for k in 0..n {
                let id = app.automix.queue[k];
                let (r, resp) = ui.allocate_exact_size(vec2(w, row_h), Sense::click_and_drag());
                if k % 2 == 1 {
                    ui.painter().rect_filled(r, 0.0, theme::PANEL_HI.gamma_multiply(0.5));
                }
                if resp.hovered() {
                    ui.painter().rect_filled(r, 2.0, theme::BUTTON_HOVER.gamma_multiply(0.6));
                }
                row_text(ui, r, &cols, track_cells(app, format!("{}", k + 1), id, false));
                // Remove button.
                let xr = egui::Rect::from_min_size(
                    egui::pos2(r.right() - cols[6], r.top() + 2.0),
                    vec2(cols[6] - 4.0, row_h - 4.0),
                );
                let x = ui.interact(xr, ui.id().with(("am_rm", k)), Sense::click());
                ui.painter().text(
                    xr.center(),
                    Align2::CENTER_CENTER,
                    "🗙",
                    FontId::proportional(11.0),
                    if x.hovered() { theme::RED } else { theme::TEXT_DIM },
                );
                if x.on_hover_text(tr("Aus der Automix-Liste entfernen")).clicked() {
                    remove = Some(k);
                }
                if resp.drag_started() {
                    resp.dnd_set_drag_payload(QueueRow(k));
                }
                let dragging = egui::DragAndDrop::has_payload_of_type::<QueueRow>(ui.ctx())
                    || egui::DragAndDrop::has_payload_of_type::<TrackId>(ui.ctx());
                if dragging && resp.contains_pointer() {
                    ui.painter().line_segment(
                        [r.left_top(), r.right_top()],
                        Stroke::new(2.0_f32, AUTOMIX),
                    );
                }
                if let Some(from) = resp.dnd_release_payload::<QueueRow>() {
                    moved = Some((from.0, k));
                }
                if let Some(t) = resp.dnd_release_payload::<TrackId>() {
                    dropped = Some((*t, k));
                }
                resp.context_menu(|ui| {
                    if ui.button(tr("Als Nächstes spielen")).clicked() {
                        moved = Some((k, 0));
                        ui.close_menu();
                    }
                    if ui.button(tr("Aus der Automix-Liste entfernen")).clicked() {
                        remove = Some(k);
                        ui.close_menu();
                    }
                });
            }
            // Free space below the list accepts drops (at the end).
            let rest = ui.available_height().max(40.0);
            let (r, resp) = ui.allocate_exact_size(vec2(w, rest), Sense::hover());
            if egui::DragAndDrop::has_payload_of_type::<TrackId>(ui.ctx()) && resp.contains_pointer() {
                ui.painter().rect_stroke(
                    r.shrink(2.0),
                    4.0,
                    Stroke::new(1.5_f32, AUTOMIX),
                    egui::StrokeKind::Inside,
                );
            }
            if let Some(t) = resp.dnd_release_payload::<TrackId>() {
                dropped = Some((*t, n));
            }
            if let Some(from) = resp.dnd_release_payload::<QueueRow>() {
                moved = Some((from.0, n));
            }
        });
    let q = &mut app.automix.queue;
    if let Some(k) = remove.filter(|&k| k < q.len()) {
        q.remove(k);
        app.automix.dirty = true;
    }
    if let Some((from, to)) = moved {
        if from < q.len() && from != to {
            let id = q.remove(from);
            let to = if to > from { to - 1 } else { to }.min(q.len());
            q.insert(to, id);
            app.automix.dirty = true;
        }
    }
    if let Some((id, at)) = dropped {
        if app.library.get(id).is_some() {
            let at = at.min(q.len());
            q.insert(at, id);
            app.automix.dirty = true;
        }
    }
}
