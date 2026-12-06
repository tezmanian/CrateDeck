//! Sampler management UI: bank manager window, slot editor, sample list in
//! the library and the record controls.

use std::path::PathBuf;

use eframe::egui::{self, pos2, vec2, Align, Color32, Layout, Rect, RichText, Sense, Stroke};
use egui_extras::{Column, TableBuilder};

use core_audio::capture::{source, state};

use super::theme;
use super::widgets::{self, ButtonStyle};
use crate::app::CrateDeckApp;
use crate::i18n::tr;
use crate::sample_rec::REC_BEATS;
use crate::sampler::{Bank, BEAT_CHOICES};
use crate::samples::SampleSort;

/// Drag payload: a sample file from the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleDrop(pub PathBuf);

fn fmt_secs(s: f64) -> String {
    if s >= 60.0 {
        format!("{}:{:04.1}", (s / 60.0) as u32, s % 60.0)
    } else {
        format!("{s:.1} s")
    }
}

// ---------------------------------------------------------------------------
// Bank manager
// ---------------------------------------------------------------------------

/// Window "Sampler banks": list, new, rename, duplicate, delete, export,
/// import, missing files.
pub fn banks_window(app: &mut CrateDeckApp, ctx: &egui::Context) {
    if !app.sampler.banks_open {
        return;
    }
    let mut open = true;
    egui::Window::new(tr("Sampler-Banken"))
        .id(egui::Id::new("sampler_banks_window"))
        .open(&mut open)
        .default_width(560.0)
        .show(ctx, |ui| {
            let dir = Bank::dir();
            let active = app.sampler.bank.name.clone();
            // New bank / import.
            ui.horizontal(|ui| {
                let text = app.sampler.new_bank.get_or_insert_with(String::new);
                ui.add(
                    egui::TextEdit::singleline(text)
                        .hint_text(tr("Name der neuen Bank"))
                        .desired_width(180.0),
                );
                let name = text.trim().to_string();
                if ui
                    .add_enabled(!name.is_empty(), egui::Button::new(tr("Neu")))
                    .clicked()
                {
                    app.sampler.new_bank = None;
                    app.bank_create(&name, ctx);
                }
                ui.separator();
                if ui.button(tr("Importieren …")).clicked() {
                    app.bank_import();
                }
            });
            ui.separator();
            let list = crate::sampler_banks::list_detailed(&dir);
            egui::Grid::new("bank_list")
                .striped(true)
                .num_columns(3)
                .show(ui, |ui| {
                    for b in &list {
                        let is_active = b.name == active;
                        // Name (or rename field).
                        let editing = app
                            .sampler
                            .rename_bank
                            .as_ref()
                            .is_some_and(|(o, _)| *o == b.name);
                        if editing {
                            let (old, text) = app.sampler.rename_bank.clone().unwrap_or_default();
                            let mut t = text;
                            let r = ui.add(egui::TextEdit::singleline(&mut t).desired_width(160.0));
                            let enter =
                                r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            app.sampler.rename_bank = Some((old.clone(), t.clone()));
                            if enter {
                                if app.bank_rename(&old, &t) {
                                    app.sampler.rename_bank = None;
                                }
                            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                app.sampler.rename_bank = None;
                            }
                        } else {
                            let mut label = RichText::new(&b.name);
                            if is_active {
                                label = label.strong().color(theme::LOOP);
                            }
                            ui.label(label);
                        }
                        // Status.
                        match &b.error {
                            Some(e) => {
                                ui.label(RichText::new(tr("nicht lesbar")).color(theme::RED))
                                    .on_hover_text(e);
                            }
                            None => {
                                let mut s = tf!("{} / 16 Slots", "{} / 16 slots", b.used);
                                if is_active {
                                    s.push_str(&format!(" · {}", tr("aktiv")));
                                }
                                ui.label(RichText::new(s).color(theme::TEXT_DIM));
                            }
                        }
                        // Actions.
                        ui.horizontal(|ui| {
                            if b.error.is_none()
                                && !is_active
                                && ui.small_button(tr("Laden")).clicked()
                            {
                                app.sampler_switch_bank(&b.name, ctx);
                            }
                            if b.error.is_none() && ui.small_button(tr("Umbenennen")).clicked() {
                                app.sampler.rename_bank = Some((b.name.clone(), b.name.clone()));
                            }
                            if b.error.is_none() && ui.small_button(tr("Duplizieren")).clicked() {
                                app.bank_duplicate(&b.name);
                            }
                            if b.error.is_none() && ui.small_button(tr("Exportieren …")).clicked()
                            {
                                if is_active {
                                    app.sampler_save();
                                }
                                app.bank_export(&b.name);
                            }
                            let confirm =
                                app.sampler.confirm_delete.as_deref() == Some(b.name.as_str());
                            if confirm {
                                if ui
                                    .small_button(
                                        RichText::new(tr("Wirklich löschen")).color(theme::RED),
                                    )
                                    .on_hover_text(tr(
                                        "Löscht nur die Bank-Datei, keine Audiodateien",
                                    ))
                                    .clicked()
                                {
                                    app.sampler.confirm_delete = None;
                                    app.bank_delete(&b.name, ctx);
                                }
                                if ui.small_button(tr("Abbrechen")).clicked() {
                                    app.sampler.confirm_delete = None;
                                }
                            } else if ui.small_button(tr("Löschen")).clicked() {
                                app.sampler.confirm_delete = Some(b.name.clone());
                            }
                        });
                        ui.end_row();
                    }
                });
            ui.separator();
            // Missing files in all banks.
            let missing = crate::sampler_banks::missing_files(&dir);
            ui.label(RichText::new(tr("Fehlende Dateien")).strong());
            if missing.is_empty() {
                ui.label(
                    RichText::new(tr("Keine – alle Samples gefunden.")).color(theme::TEXT_DIM),
                );
            } else {
                let mut seen: Vec<PathBuf> = Vec::new();
                egui::ScrollArea::vertical()
                    .max_height(160.0)
                    .show(ui, |ui| {
                        for (bank, slot, path) in &missing {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("{bank} · Slot {}", slot + 1))
                                        .color(theme::TEXT_DIM),
                                );
                                ui.label(path.display().to_string());
                                if !seen.contains(path)
                                    && ui.small_button(tr("Datei suchen …")).clicked()
                                {
                                    app.sampler_relink(path, ctx);
                                }
                                seen.push(path.clone());
                            });
                        }
                    });
            }
        });
    if !open {
        app.sampler.banks_open = false;
        app.sampler.rename_bank = None;
        app.sampler.confirm_delete = None;
        app.samples_recount();
    }
}

// ---------------------------------------------------------------------------
// Slot editor
// ---------------------------------------------------------------------------

/// Window "Edit sample": waveform with start/end markers, fades, gain,
/// normalise, beats. Changes apply on the next play; the file is untouched.
pub fn editor_window(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some(ed) = app.sampler.editor.clone() else {
        return;
    };
    let slot = ed.slot;
    let mut open = true;
    let mut commit = false;
    let title = format!("{} – Slot {}", tr("Sample bearbeiten"), slot + 1);
    egui::Window::new(title)
        .id(egui::Id::new("sampler_editor"))
        .open(&mut open)
        .default_width(620.0)
        .show(ctx, |ui| {
            let def = app.sampler.bank.slots[slot].clone();
            let Some(path) = def.path.clone() else {
                ui.label(tr("Der Slot ist leer."));
                return;
            };
            ui.label(
                RichText::new(path.display().to_string())
                    .color(theme::TEXT_DIM)
                    .size(11.0),
            );
            let dur = ed.duration.max(0.001);
            let mut start = def.start_sec.unwrap_or(0.0).clamp(0.0, dur);
            let mut end = def.end_sec.unwrap_or(dur).clamp(start, dur);
            // Waveform with markers.
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), 110.0), Sense::click_and_drag());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 4.0, theme::BG);
            match &ed.wave {
                Some(w) if !w.is_empty() => {
                    let cw = rect.width() / w.len() as f32;
                    for (i, v) in w.iter().enumerate() {
                        let x = rect.left() + i as f32 * cw;
                        let h = v.min(1.0) * rect.height() * 0.48;
                        p.line_segment(
                            [pos2(x, rect.center().y - h), pos2(x, rect.center().y + h)],
                            Stroke::new(cw.max(1.0), theme::DECK_A.gamma_multiply(0.8)),
                        );
                    }
                }
                _ => {
                    p.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        tr("Waveform wird geladen …"),
                        egui::FontId::proportional(12.0),
                        theme::TEXT_DIM,
                    );
                }
            }
            let x_of = |t: f64| rect.left() + (t / dur) as f32 * rect.width();
            let t_of = |x: f32| ((x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64 * dur;
            // Dim outside the region.
            p.rect_filled(
                Rect::from_min_max(rect.left_top(), pos2(x_of(start), rect.bottom())),
                0.0,
                Color32::from_black_alpha(150),
            );
            p.rect_filled(
                Rect::from_min_max(pos2(x_of(end), rect.top()), rect.right_bottom()),
                0.0,
                Color32::from_black_alpha(150),
            );
            for (t, c) in [(start, theme::PLAY), (end, theme::RED)] {
                p.line_segment(
                    [pos2(x_of(t), rect.top()), pos2(x_of(t), rect.bottom())],
                    Stroke::new(2.0_f32, c),
                );
            }
            // Drag the nearer marker.
            let drag_id = egui::Id::new(("editor_marker", slot));
            if resp.drag_started() {
                if let Some(pt) = resp.interact_pointer_pos() {
                    let near_start = (pt.x - x_of(start)).abs() <= (pt.x - x_of(end)).abs();
                    ui.data_mut(|d| d.insert_temp(drag_id, near_start));
                }
            }
            if resp.dragged() {
                if let (Some(pt), Some(near_start)) = (
                    resp.interact_pointer_pos(),
                    ui.data(|d| d.get_temp::<bool>(drag_id)),
                ) {
                    let t = t_of(pt.x);
                    if near_start {
                        start = t.min(end - 0.01).max(0.0);
                    } else {
                        end = t.max(start + 0.01).min(dur);
                    }
                }
            }
            if resp.drag_stopped() {
                commit = true;
            }
            let mut d2 = def.clone();
            if ed.wave.is_some() {
                d2.start_sec = (start > 0.0005).then_some(start);
                d2.end_sec = (end < dur - 0.0005).then_some(end);
            }
            // Numbers.
            egui::Grid::new("editor_fields")
                .num_columns(4)
                .show(ui, |ui| {
                    ui.label(tr("Start (s)"));
                    let mut s = d2.start_sec.unwrap_or(0.0);
                    let r = ui.add(
                        egui::DragValue::new(&mut s)
                            .speed(0.005)
                            .range(0.0..=end)
                            .max_decimals(3),
                    );
                    if r.changed() {
                        d2.start_sec = (s > 0.0).then_some(s);
                    }
                    commit |= r.drag_stopped() || r.lost_focus();
                    ui.label(tr("Ende (s)"));
                    let mut e = d2.end_sec.unwrap_or(dur);
                    let r = ui.add(
                        egui::DragValue::new(&mut e)
                            .speed(0.005)
                            .range(start..=dur)
                            .max_decimals(3),
                    );
                    if r.changed() {
                        d2.end_sec = (e < dur).then_some(e);
                    }
                    commit |= r.drag_stopped() || r.lost_focus();
                    ui.end_row();
                    ui.label(tr("Fade-in (ms)"));
                    let r = ui.add(
                        egui::DragValue::new(&mut d2.fade_in_ms)
                            .speed(1.0)
                            .range(0.0..=5000.0),
                    );
                    commit |= r.drag_stopped() || r.lost_focus();
                    ui.label(tr("Fade-out (ms)"));
                    let r = ui.add(
                        egui::DragValue::new(&mut d2.fade_out_ms)
                            .speed(1.0)
                            .range(0.0..=5000.0),
                    );
                    commit |= r.drag_stopped() || r.lost_focus();
                    ui.end_row();
                    ui.label(tr("Verstärkung (dB)"));
                    let r = ui.add(
                        egui::DragValue::new(&mut d2.gain_db)
                            .speed(0.1)
                            .range(-24.0..=24.0)
                            .max_decimals(1),
                    );
                    commit |= r.drag_stopped() || r.lost_focus();
                    if ui
                        .add_enabled(ed.samples.is_some(), egui::Button::new(tr("Normalisieren")))
                        .on_hover_text(tr("Lauteste Stelle im Bereich auf −0,3 dB"))
                        .clicked()
                    {
                        if let Some((s, sr)) = &ed.samples {
                            let frames = s.len() / 2;
                            let a =
                                ((d2.start_sec.unwrap_or(0.0) * *sr as f64) as usize).min(frames);
                            let b = ((d2.end_sec.unwrap_or(dur) * *sr as f64) as usize)
                                .clamp(a, frames);
                            let pk = crate::sampler::peak(&s[a * 2..b * 2]);
                            if pk > 1e-6 {
                                d2.gain_db = -20.0 * pk.log10() - 0.3;
                                commit = true;
                            }
                        }
                    }
                    ui.label("Beats");
                    ui.horizontal(|ui| {
                        for b in BEAT_CHOICES {
                            if ui
                                .selectable_value(&mut d2.beats, b, format!("{b}"))
                                .clicked()
                            {
                                commit = true;
                            }
                        }
                    });
                    ui.end_row();
                });
            ui.horizontal(|ui| {
                if ui.button(tr("Anhören")).clicked() {
                    app.engine.send(core_audio::Command::SamplerTrigger(slot));
                }
                if ui.button(tr("Zurücksetzen")).clicked() {
                    d2.start_sec = None;
                    d2.end_sec = None;
                    d2.fade_in_ms = 0.0;
                    d2.fade_out_ms = 0.0;
                    d2.gain_db = 0.0;
                    commit = true;
                }
                ui.label(
                    RichText::new(tr("Die Originaldatei wird nicht verändert."))
                        .size(11.0)
                        .color(theme::TEXT_DIM),
                );
            });
            app.sampler.bank.slots[slot] = d2;
        });
    if commit {
        app.sampler_reload(slot, ctx);
        app.sampler_save();
    }
    if !open {
        app.sampler.editor = None;
        app.sampler_save();
    }
}

// ---------------------------------------------------------------------------
// Sample list (library area)
// ---------------------------------------------------------------------------

/// The sample list instead of the track table.
pub fn samples_view(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut app.samples.query)
                .hint_text(tr("Samples suchen: Name, Kategorie …"))
                .desired_width(260.0),
        );
        let n = app.samples.list.len();
        ui.label(RichText::new(tf!("{n} Samples", "{n} samples")).color(theme::TEXT_DIM));
        if app.samples.scanning {
            ui.spinner();
        }
        if ui.button(tr("Neu einlesen")).clicked() {
            app.samples_rescan();
        }
        if ui.button(tr("Sampler-Banken …")).clicked() {
            app.sampler.banks_open = true;
        }
        if ui
            .button(tr("Ordner …"))
            .on_hover_text(tr("Einstellungen → Sampler"))
            .clicked()
        {
            app.settings.open = true;
            app.settings.page = crate::ui::settings::Page::Sampler;
        }
    });
    ui.add_space(2.0);
    let rows = crate::samples::view(&app.samples.list, &app.samples.query, app.samples.sort);
    if app.samples.list.is_empty() {
        ui.add_space(20.0);
        ui.label(
            RichText::new(tf!(
                "Noch keine Samples. Audiodateien in den Sample-Ordner legen: {}",
                "No samples yet. Put audio files into the sample folder: {}",
                crate::samples::default_dir().display()
            ))
            .color(theme::TEXT_DIM),
        );
        return;
    }
    let cats = app.samples.index.all_categories();
    let mut set_cat: Option<(PathBuf, String)> = None;
    let mut preview: Option<PathBuf> = None;
    let playing = app.engine.shared.sampler_status.preview_playing.get();
    let header = |app: &mut CrateDeckApp, ui: &mut egui::Ui, label: &str, col: SampleSort| {
        let (s, asc) = app.samples.sort;
        let arrow = if s == col {
            if asc {
                " ▲"
            } else {
                " ▼"
            }
        } else {
            ""
        };
        if ui
            .add(
                egui::Label::new(RichText::new(format!("{label}{arrow}")).strong())
                    .sense(Sense::click()),
            )
            .clicked()
        {
            app.samples.sort = (col, if s == col { !asc } else { true });
        }
    };
    TableBuilder::new(ui)
        .striped(true)
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::exact(28.0))
        .column(Column::initial(280.0).at_least(100.0).clip(true))
        .column(Column::initial(70.0))
        .column(Column::initial(56.0))
        .column(Column::initial(60.0))
        .column(Column::initial(110.0))
        .column(Column::remainder())
        .header(22.0, |mut h| {
            h.col(|_| {});
            h.col(|ui| header(app, ui, tr("Name"), SampleSort::Name));
            h.col(|ui| header(app, ui, tr("Dauer"), SampleSort::Duration));
            h.col(|ui| header(app, ui, "Beats", SampleSort::Beats));
            h.col(|ui| header(app, ui, "BPM", SampleSort::Bpm));
            h.col(|ui| header(app, ui, tr("Kategorie"), SampleSort::Category));
            h.col(|ui| header(app, ui, tr("In Banken"), SampleSort::Used));
        })
        .body(|body| {
            body.rows(22.0, rows.len(), |mut row| {
                let s = &app.samples.list[rows[row.index()]];
                let path = s.path.clone();
                let selected = app.samples.selected.as_ref() == Some(&path);
                row.set_selected(selected);
                let is_prev = playing && app.samples.preview.as_ref() == Some(&path);
                row.col(|ui| {
                    if ui
                        .small_button(if is_prev { "■" } else { "▶" })
                        .on_hover_text(tr("Im Kopfhörer vorhören"))
                        .clicked()
                    {
                        preview = Some(path.clone());
                    }
                });
                row.col(|ui| {
                    ui.add(egui::Label::new(&s.name).truncate().selectable(false));
                });
                row.col(|ui| {
                    ui.label(RichText::new(fmt_secs(s.meta.duration)).monospace());
                });
                row.col(|ui| {
                    ui.label(
                        s.meta
                            .beats
                            .map(|b| format!("{b}"))
                            .unwrap_or_else(|| "—".into()),
                    );
                });
                row.col(|ui| {
                    ui.label(
                        RichText::new(
                            s.meta
                                .bpm
                                .map(|b| format!("{b:.1}"))
                                .unwrap_or_else(|| "—".into()),
                        )
                        .monospace(),
                    );
                });
                row.col(|ui| {
                    let cur = if s.meta.category.is_empty() {
                        "—".to_string()
                    } else {
                        s.meta.category.clone()
                    };
                    ui.menu_button(cur, |ui| {
                        for c in &cats {
                            if ui.button(c).clicked() {
                                set_cat = Some((path.clone(), c.clone()));
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        let mut t = std::mem::take(&mut app.samples.new_category);
                        ui.add(
                            egui::TextEdit::singleline(&mut t)
                                .hint_text(tr("Neue Kategorie …"))
                                .desired_width(120.0),
                        );
                        if ui.button(tr("Übernehmen")).clicked() && !t.trim().is_empty() {
                            set_cat = Some((path.clone(), t.trim().to_string()));
                            t.clear();
                            ui.close_menu();
                        }
                        app.samples.new_category = t;
                    });
                });
                row.col(|ui| {
                    ui.label(if s.used_in > 0 {
                        format!("{}", s.used_in)
                    } else {
                        "—".into()
                    });
                });
                let resp = row.response();
                if resp.clicked() {
                    app.samples.selected = Some(path.clone());
                }
                if resp.double_clicked() {
                    preview = Some(path.clone());
                }
                if resp.drag_started() {
                    resp.dnd_set_drag_payload(SampleDrop(path.clone()));
                }
            });
        });
    if let Some((p, c)) = set_cat {
        app.sample_set_category(&p, &c);
    }
    if let Some(p) = preview {
        app.sample_preview(&p);
    }
    let _ = ctx;
}

// ---------------------------------------------------------------------------
// Recording controls (sampler pad mode, second row)
// ---------------------------------------------------------------------------

/// REC button with source/length menu; blinks red while recording.
pub fn rec_button(app: &mut CrateDeckApp, ui: &mut egui::Ui, w: f32) {
    let ctx = ui.ctx().clone();
    let (st, progress) = crate::sample_rec::rec_display(app);
    let time = ctx.input(|i| i.time);
    let blink = (time * 3.0).fract() < 0.5;
    let label = match st {
        state::WAITING => "REC …".to_string(),
        state::RECORDING if app.capture.beats > 0.0 => format!("REC {:.0} %", progress * 100.0),
        state::RECORDING => format!("REC {progress:.1} s"),
        _ => "REC".to_string(),
    };
    let active = st != state::IDLE && (st == state::WAITING || blink);
    let r = widgets::dj_button(
        ui,
        &label,
        vec2(w, 20.0),
        ButtonStyle {
            color: theme::RED,
            active,
            text_size: 11.0,
        },
    )
    .on_hover_text(tr(
        "Sample aufnehmen – Rechtsklick: Quelle, Länge, Ziel-Slot",
    ));
    if st != state::IDLE {
        ctx.request_repaint();
    }
    if r.clicked() {
        app.sample_rec_toggle();
    }
    r.context_menu(|ui| rec_menu(app, ui));
}

/// Source, length and target slot of the next recording.
pub fn rec_menu(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(RichText::new(tr("Quelle")).strong());
    ui.radio_value(&mut app.capture.source, source::MASTER, "Master");
    for d in 0..core_audio::NUM_DECKS {
        ui.radio_value(
            &mut app.capture.source,
            source::DECK0 + d as u32,
            tf!("Deck {}", "Deck {}", crate::shortcuts::deck_letter(d)),
        );
    }
    let input_ok = app.rec_input_available();
    ui.add_enabled_ui(input_ok, |ui| {
        ui.radio_value(&mut app.capture.source, source::INPUT, tr("Audio-Eingang"))
            .on_disabled_hover_text(tr("Der Audio-Eingang wird gerade für Timecode benutzt"));
    });
    if !input_ok && app.capture.source == source::INPUT {
        app.capture.source = source::MASTER;
    }
    ui.separator();
    ui.label(RichText::new(tr("Länge")).strong());
    ui.horizontal(|ui| {
        for b in REC_BEATS {
            let label = if b == 0.0 {
                tr("frei").to_string()
            } else {
                format!("{b}")
            };
            ui.selectable_value(&mut app.capture.beats, b, label);
        }
    });
    ui.label(
        RichText::new(tr(
            "Beats im Tempo des Sync-Masters; mit QUANT ab dem nächsten Beat",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    ui.separator();
    ui.label(RichText::new(tr("Ziel")).strong());
    let mut next_free = app.capture.slot.is_none();
    if ui.radio(next_free, tr("nächster freier Slot")).clicked() {
        next_free = true;
        app.capture.slot = None;
    }
    if !next_free || ui.radio(false, tr("Slot wählen:")).clicked() {
        let mut s = app.capture.slot.unwrap_or(0) + 1;
        ui.add(egui::DragValue::new(&mut s).range(1..=16));
        app.capture.slot = Some(s - 1);
    }
}

// ---------------------------------------------------------------------------
// Settings → Sampler
// ---------------------------------------------------------------------------

/// Sample folders and the bank manager.
pub fn sampler_settings(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(RichText::new(tr("Sample-Ordner")).strong());
    ui.label(
        RichText::new(tf!(
            "Standard: {} (immer dabei, Aufnahmen landen hier)",
            "Default: {} (always used, recordings go here)",
            crate::samples::default_dir().display()
        ))
        .color(theme::TEXT_DIM),
    );
    let mut remove = None;
    for (i, f) in app.cfg.sample_folders.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(f.display().to_string());
            if ui
                .small_button("✕")
                .on_hover_text(tr("Ordner entfernen"))
                .clicked()
            {
                remove = Some(i);
            }
        });
    }
    let mut changed = false;
    if let Some(i) = remove {
        app.cfg.sample_folders.remove(i);
        changed = true;
    }
    if ui.button(tr("Ordner hinzufügen …")).clicked() {
        if let Some(p) = rfd::FileDialog::new()
            .set_title(tr("Sample-Ordner"))
            .pick_folder()
        {
            if !app.cfg.sample_folders.contains(&p) {
                app.cfg.sample_folders.push(p);
                changed = true;
            }
        }
    }
    if changed {
        if !app.demo_mode {
            app.cfg.save();
        }
        app.samples_restart();
    }
    ui.separator();
    ui.label(RichText::new(tr("Sampler-Banken")).strong());
    ui.horizontal(|ui| {
        ui.label(tf!("Aktiv: {}", "Active: {}", app.sampler.bank.name));
        if ui.button(tr("Banken verwalten …")).clicked() {
            app.sampler.banks_open = true;
        }
    });
}
