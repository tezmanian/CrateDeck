//! Library browser: sources (collection, history, playlists, crates),
//! instant search and a virtualised, sortable track table that stays fast
//! with 50 000+ rows (only visible rows are laid out).

use crate::i18n::tr;
use eframe::egui::{self, vec2, Align, Layout, RichText, Sense, Stroke};
use egui_extras::{Column, TableBuilder};

use core_audio::NUM_DECKS;
use library::{ListKind, SortColumn, Source, TrackId};

use super::{theme, widgets};
use crate::app::CrateDeckApp;
use crate::shortcuts::deck_letter;

/// Draw the browser.
pub fn browser(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.horizontal_top(|ui| {
        let h = ui.available_height();
        ui.allocate_ui_with_layout(vec2(200.0, h), Layout::top_down(Align::Min), |ui| {
            sidebar(app, ui);
        });
        ui.separator();
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), h),
            Layout::top_down(Align::Min),
            |ui| {
                if app.automix.show {
                    super::automix_ui::automix_view(app, ui);
                    return;
                }
                if app.samples.show {
                    super::sampler_extra::samples_view(app, ui, ctx);
                    return;
                }
                toolbar(app, ui, ctx);
                ui.add_space(2.0);
                if app.library.is_empty() {
                    welcome(app, ui, ctx);
                } else {
                    table(app, ui, ctx);
                }
            },
        );
    });
}

fn source_entry(
    app: &mut CrateDeckApp,
    ui: &mut egui::Ui,
    src: Source,
    label: String,
) -> egui::Response {
    let selected = app.browser.source == src && !app.samples.show;
    let resp = ui.add_sized(
        vec2(ui.available_width(), 20.0),
        egui::SelectableLabel::new(selected, label),
    );
    if resp.clicked() {
        app.browser.source = src;
        app.samples.show = false;
        app.automix.show = false;
        if matches!(src, Source::History | Source::List(_)) {
            app.browser.sort = SortColumn::Index;
            app.browser.ascending = true;
        }
    }
    resp
}

fn sidebar(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical()
        .id_salt("sidebar")
        .show(ui, |ui| {
            widgets::caption(ui, tr("BIBLIOTHEK"));
            let n = app.library.len();
            source_entry(
                app,
                ui,
                Source::Collection,
                tf!("♫ Sammlung ({n})", "♫ Collection ({n})"),
            );
            let hn = app.library.history().len();
            source_entry(
                app,
                ui,
                Source::History,
                tf!("⟲ Verlauf ({hn})", "⟲ History ({hn})"),
            );
            // Sample list (sampler sounds from the sample folders).
            let sn = app.samples.list.len();
            if ui
                .add_sized(
                    vec2(ui.available_width(), 20.0),
                    egui::SelectableLabel::new(
                        app.samples.show,
                        tf!("♪ Samples ({sn})", "♪ Samples ({sn})"),
                    ),
                )
                .clicked()
            {
                app.samples.show = true;
                app.automix.show = false;
            }
            super::automix_ui::sidebar_entry(app, ui);
            ui.add_space(6.0);
            for (kind, title, icon) in [
                (ListKind::Playlist, "PLAYLISTS", "☰"),
                (ListKind::Crate, "CRATES", "▣"),
            ] {
                ui.horizontal(|ui| {
                    widgets::caption(ui, title);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button("+")
                            .on_hover_text(tr("Neu anlegen"))
                            .clicked()
                        {
                            let name = if kind == ListKind::Playlist {
                                tr("Neue Playlist")
                            } else {
                                tr("Neue Crate")
                            };
                            if let Ok(id) = app.library.create_list(name, kind) {
                                app.browser.renaming = Some((id, name.to_string()));
                                app.browser.source = Source::List(id);
                            }
                        }
                    });
                });
                let lists: Vec<(u64, String, usize)> = app
                    .library
                    .lists()
                    .iter()
                    .filter(|l| l.kind == kind)
                    .map(|l| (l.id, l.name.clone(), l.tracks.len()))
                    .collect();
                for (id, name, count) in lists {
                    if let Some((rid, rname)) = app.browser.renaming.as_mut() {
                        if *rid == id {
                            let r = ui.text_edit_singleline(rname);
                            r.request_focus();
                            if r.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                let (rid, rname) = app.browser.renaming.take().unwrap_or_default();
                                let _ = app.library.rename_list(rid, rname.trim());
                            }
                            continue;
                        }
                    }
                    let resp = source_entry(
                        app,
                        ui,
                        Source::List(id),
                        format!("{icon} {name} ({count})"),
                    );
                    if egui::DragAndDrop::has_payload_of_type::<TrackId>(ui.ctx())
                        && resp.contains_pointer()
                    {
                        ui.painter().rect_stroke(
                            resp.rect,
                            3.0,
                            Stroke::new(1.5_f32, theme::LOOP),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if let Some(t) = resp.dnd_release_payload::<TrackId>() {
                        let _ = app.library.add_to_list(id, &[*t]);
                        app.set_status(tf!("Zu „{name}“ hinzugefügt", "Added to “{name}”"), false);
                        app.invalidate_view();
                    }
                    resp.context_menu(|ui| {
                        if ui.button(tr("Playlist an Automix senden")).clicked() {
                            let ids = app.library.source_ids(Source::List(id));
                            let n = app.automix_add(&ids, false);
                            app.set_status(
                                tf!(
                                    "{} Tracks aus „{name}“ in der Automix-Liste",
                                    "{} tracks from “{name}” added to Automix",
                                    n
                                ),
                                false,
                            );
                            ui.close_menu();
                        }
                        if ui.button(tr("Stems für alle Tracks berechnen")).clicked() {
                            let tracks: Vec<library::Track> = app
                                .library
                                .source_ids(Source::List(id))
                                .iter()
                                .filter_map(|t| app.library.get(*t).cloned())
                                .filter(|t| !t.stems_cached)
                                .collect();
                            app.set_status(
                                tf!(
                                    "Stems für {} Tracks aus „{name}“ werden berechnet",
                                    "Computing stems for {} tracks from “{name}”",
                                    tracks.len()
                                ),
                                false,
                            );
                            app.stem_batch.queue(tracks, app.stem_model());
                            ui.close_menu();
                        }
                        if ui.button(tr("Umbenennen")).clicked() {
                            app.browser.renaming = Some((id, name.clone()));
                            ui.close_menu();
                        }
                        if ui.button(tr("Löschen")).clicked() {
                            let _ = app.library.delete_list(id);
                            if app.browser.source == Source::List(id) {
                                app.browser.source = Source::Collection;
                            }
                            ui.close_menu();
                        }
                    });
                }
                ui.add_space(6.0);
            }
        });
}

fn toolbar(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.horizontal(|ui| {
        let search = ui.add(
            egui::TextEdit::singleline(&mut app.browser.query)
                .hint_text(tr(
                    "🔍 Suche: Titel, Artist, Genre, BPM, Tonart …  (Strg+F)",
                ))
                .desired_width(360.0),
        );
        if app.browser.focus_search {
            search.request_focus();
            app.browser.focus_search = false;
        }
        if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            app.browser.query.clear();
            search.surrender_focus();
        }
        if !app.browser.query.is_empty()
            && ui
                .small_button("✕")
                .on_hover_text(tr("Suche leeren"))
                .clicked()
        {
            app.browser.query.clear();
        }
        ui.label(
            RichText::new(tf!("{} Treffer", "{} results", app.browser.view.len()))
                .size(11.5)
                .color(theme::TEXT_DIM),
        );
        // "Matches …": reference deck chosen by right-click (default: sync master).
        let refd = compat_deck(app);
        let has_ref = deck_a_key(app).is_some();
        let label = if app.cfg.decks() == 2 && app.browser.compat_deck.is_none() {
            tr("Passt zu Deck A").to_string()
        } else {
            tf!("Passt zu Deck {}", "Matches deck {}", deck_letter(refd))
        };
        let r = ui
            .add_enabled(
                has_ref,
                egui::SelectableLabel::new(app.browser.filter_compat, label),
            )
            .on_hover_text(tf!(
                "Nur Tracks, deren Tonart harmonisch zu Deck {} passt – Rechtsklick: Deck wählen",
                "Only tracks whose key mixes with deck {} – right-click: choose the deck",
                deck_letter(refd)
            ));
        if r.clicked() {
            app.browser.filter_compat = !app.browser.filter_compat;
        }
        r.context_menu(|ui| {
            if ui
                .radio(
                    app.browser.compat_deck.is_none(),
                    tr("Sync-Master (sonst Deck A)"),
                )
                .clicked()
            {
                app.browser.compat_deck = None;
                ui.close_menu();
            }
            for d in 0..app.cfg.decks() {
                if ui
                    .radio(
                        app.browser.compat_deck == Some(d),
                        tf!("Deck {}", "Deck {}", deck_letter(d)),
                    )
                    .clicked()
                {
                    app.browser.compat_deck = Some(d);
                    ui.close_menu();
                }
            }
        });
        if ui
            .selectable_label(app.browser.filter_stems, tr("Nur mit Stems"))
            .on_hover_text(tr("Nur Tracks mit vorberechneten Stems"))
            .clicked()
        {
            app.browser.filter_stems = !app.browser.filter_stems;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(tr("📁 Ordner importieren …")).clicked() {
                super::import_folder_dialog(app, ctx);
            }
            let sel = app.browser.selected;
            for d in (0..app.cfg.decks()).rev() {
                let b = ui.add_enabled(
                    sel.is_some(),
                    egui::Button::new(
                        RichText::new(tf!("▶ Deck {}", "▶ Deck {}", deck_letter(d)))
                            .color(theme::deck_color(d)),
                    ),
                );
                if b.on_hover_text(tr("Ausgewählten Track laden")).clicked() {
                    if let Some(id) = sel {
                        app.load_track(d, id, ctx);
                    }
                }
            }
        });
    });
}

fn welcome(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.add_space(20.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(tr("Noch keine Musik in der Bibliothek"))
                .size(18.0)
                .strong(),
        );
        ui.label(
            RichText::new(tr(
                "Importiere einen Ordner, ziehe Dateien ins Fenster oder probiere die Demo-Tracks.",
            ))
            .color(theme::TEXT_DIM),
        );
        super::formats_info(ui);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let w = 220.0 * 3.0 + 16.0;
            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
            if ui
                .add_sized(
                    vec2(220.0, 32.0),
                    egui::Button::new(tr("📁 Ordner importieren …")),
                )
                .clicked()
            {
                super::import_folder_dialog(app, ctx);
            }
            if ui
                .add_sized(
                    vec2(220.0, 32.0),
                    egui::Button::new(tr("♫ Demo-Tracks erzeugen")),
                )
                .clicked()
            {
                super::create_demo_tracks(app, ctx);
            }
            if ui
                .add_sized(
                    vec2(220.0, 32.0),
                    egui::Button::new(tr("⇪ Rekordbox / Traktor …")),
                )
                .clicked()
            {
                super::import_external_dialog(app, ctx);
            }
        });
    });
}

fn header_cell(app: &mut CrateDeckApp, ui: &mut egui::Ui, label: &str, col: SortColumn) {
    let active = app.browser.sort == col;
    let text = RichText::new(label).strong().size(12.0).color(if active {
        theme::TEXT
    } else {
        theme::TEXT_DIM
    });
    let r = ui.add(egui::Label::new(text).sense(Sense::click()));
    if active {
        // Sort direction arrow (painted: not every font has ▲/▼).
        let c = r.rect.right_center() + vec2(8.0, 0.0);
        let s = 4.0;
        let pts = if app.browser.ascending {
            vec![
                c + vec2(-s, s * 0.6),
                c + vec2(s, s * 0.6),
                c + vec2(0.0, -s * 0.8),
            ]
        } else {
            vec![
                c + vec2(-s, -s * 0.6),
                c + vec2(s, -s * 0.6),
                c + vec2(0.0, s * 0.8),
            ]
        };
        ui.painter()
            .add(egui::Shape::convex_polygon(pts, theme::CUE, Stroke::NONE));
    }
    if r.clicked() {
        if active {
            app.browser.ascending = !app.browser.ascending;
        } else {
            app.browser.sort = col;
            app.browser.ascending = true;
        }
    }
}

/// Reference deck for the harmonic hints and the "Matches …" filter: the
/// chosen deck, otherwise the sync master, otherwise deck A.
pub fn compat_deck(app: &CrateDeckApp) -> usize {
    if let Some(d) = app.browser.compat_deck.filter(|&d| d < app.cfg.decks()) {
        return d;
    }
    let st = &app.engine.shared.deck_status;
    (0..app.cfg.decks())
        .find(|&d| st[d].leader.get() && app.decks[d].loaded.is_some())
        .unwrap_or(0)
}

/// Key the reference deck *plays* (with key shift and tempo).
pub fn deck_a_key(app: &CrateDeckApp) -> Option<String> {
    app.played_camelot(compat_deck(app))
}

/// Stem status chip for a library row.
fn stem_cell(app: &CrateDeckApp, ui: &mut egui::Ui, t: &library::Track) {
    let pink = super::deck::AI_PINK;
    let (txt, col, tip) = if app
        .stem_batch
        .current
        .load(std::sync::atomic::Ordering::Relaxed)
        == t.id
    {
        (
            format!("{:.0} %", app.stem_batch.current_progress() * 100.0),
            theme::CUE,
            tr("Stems werden gerade berechnet").to_string(),
        )
    } else if app
        .stem_batch
        .waiting
        .lock()
        .is_ok_and(|w| w.contains(&t.id))
    {
        (
            tr("wartet").into(),
            theme::TEXT_DIM,
            tr("In der Warteschlange").into(),
        )
    } else if t.stems_cached {
        if t.stems_source.starts_with("KI") {
            (
                tr("KI").into(),
                pink,
                tf!(
                    "Vorberechnet mit {}",
                    "Precomputed with {}",
                    t.stems_source.trim_start_matches("KI: ")
                ),
            )
        } else {
            (
                "DSP".into(),
                theme::TEXT_DIM,
                tr("Vorberechnet (DSP)").into(),
            )
        }
    } else {
        return;
    };
    egui::Frame::new()
        .fill(col.gamma_multiply(0.18))
        .stroke(Stroke::new(1.0_f32, col.gamma_multiply(0.7)))
        .corner_radius(3)
        .inner_margin(egui::Margin::symmetric(4, 0))
        .show(ui, |ui| {
            ui.label(RichText::new(txt).size(10.5).strong().color(col))
        })
        .response
        .on_hover_text(tip);
}

fn table(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    let view = app.browser.view.clone();
    let mkey = deck_a_key(app);
    let scroll_to = if app.browser.scroll_to_selected {
        app.browser.scroll_to_selected = false;
        app.browser
            .selected
            .and_then(|s| view.iter().position(|x| *x == s))
    } else {
        None
    };
    let row_h = 21.0;
    let mut action: Option<RowAction> = None;
    let in_list = matches!(app.browser.source, Source::List(_));
    let lists: Vec<(u64, String)> = app
        .library
        .lists()
        .iter()
        .map(|l| (l.id, l.name.clone()))
        .collect();
    let mut builder = TableBuilder::new(ui)
        .striped(true)
        .resizable(true)
        .sense(Sense::click_and_drag())
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::exact(40.0))
        .column(Column::exact(44.0))
        .column(Column::exact(56.0))
        .column(Column::initial(300.0).at_least(80.0).clip(true))
        .column(Column::initial(200.0).at_least(60.0).clip(true))
        .column(Column::initial(78.0).at_least(56.0))
        .column(Column::initial(56.0).at_least(40.0))
        .column(Column::initial(60.0).at_least(44.0))
        .column(Column::remainder().at_least(60.0).clip(true))
        .min_scrolled_height(60.0);
    if let Some(i) = scroll_to {
        builder = builder.scroll_to_row(i, Some(Align::Center));
    }
    builder
        .header(22.0, |mut h| {
            h.col(|ui| header_cell(app, ui, "#", SortColumn::Index));
            h.col(|ui| {
                ui.label(
                    RichText::new(tr("Deck"))
                        .strong()
                        .size(12.0)
                        .color(theme::TEXT_DIM),
                );
            });
            h.col(|ui| {
                ui.label(
                    RichText::new(tr("Stems"))
                        .strong()
                        .size(12.0)
                        .color(theme::TEXT_DIM),
                );
            });
            h.col(|ui| header_cell(app, ui, tr("Titel"), SortColumn::Title));
            h.col(|ui| header_cell(app, ui, "Artist", SortColumn::Artist));
            h.col(|ui| header_cell(app, ui, "BPM", SortColumn::Bpm));
            h.col(|ui| header_cell(app, ui, tr("Tonart"), SortColumn::Key));
            h.col(|ui| header_cell(app, ui, tr("Länge"), SortColumn::Duration));
            h.col(|ui| header_cell(app, ui, "Genre", SortColumn::Genre));
        })
        .body(|body| {
            body.rows(row_h, view.len(), |mut row| {
                let i = row.index();
                let id = view[i];
                let Some(t) = app.library.get(id) else { return };
                let stems_cached = t.stems_cached;
                let grid_locked = t.grid_locked;
                let selected = app.browser.selected == Some(id);
                row.set_selected(selected);
                let loaded_on: Option<usize> = (0..NUM_DECKS)
                    .find(|&d| app.decks[d].loaded.as_ref().is_some_and(|l| l.id == id));
                let dim = theme::TEXT_DIM;
                let _ = stems_cached;
                row.col(|ui| {
                    ui.label(RichText::new(format!("{}", i + 1)).color(dim).size(11.5));
                });
                row.col(|ui| {
                    if let Some(d) = loaded_on {
                        let c = theme::deck_color(d);
                        egui::Frame::new()
                            .fill(c)
                            .corner_radius(3)
                            .inner_margin(egui::Margin::symmetric(6, 0))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(deck_letter(d).to_string())
                                        .strong()
                                        .color(theme::BG),
                                )
                            });
                    }
                });
                row.col(|ui| stem_cell(app, ui, t));
                row.col(|ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&t.title).color(theme::TEXT))
                            .truncate()
                            .selectable(false),
                    );
                });
                row.col(|ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&t.artist).color(theme::TEXT))
                            .truncate()
                            .selectable(false),
                    );
                });
                row.col(|ui| {
                    // "~" marks a variable tempo (several grid markers).
                    let txt = if t.bpm > 0.0 && t.tempo_variable() {
                        format!("~{:.1}", t.bpm)
                    } else if t.bpm > 0.0 {
                        format!("{:.1}", t.bpm)
                    } else if t.analyzed {
                        "—".into()
                    } else {
                        "…".into()
                    };
                    // Grid origin: manual = loop colour, imported = dim;
                    // a padlock marks a locked grid.
                    let (col, src) = match t.grid_source {
                        library::GridSource::Manual => (theme::LOOP, tr("Grid manuell korrigiert")),
                        library::GridSource::Imported => {
                            (theme::TEXT_DIM, tr("Grid aus Rekordbox/Traktor übernommen"))
                        }
                        library::GridSource::Auto => (theme::TEXT, tr("Grid aus der Analyse")),
                    };
                    let r = ui.label(RichText::new(txt).monospace().color(col));
                    if t.grid_locked {
                        let (lr, _) =
                            ui.allocate_exact_size(vec2(12.0, 16.0), egui::Sense::hover());
                        super::deck::paint_lock(ui.painter(), lr.center(), theme::TEXT_DIM, true);
                    }
                    let mut hint = if t.grid_locked {
                        format!("{src} · {}", tr("gesperrt"))
                    } else {
                        src.to_string()
                    };
                    if t.tempo_variable() {
                        let (lo, hi) = t.beat_grid().bpm_range();
                        hint.push_str(&tf!(
                            "
Tempo variabel: {:.1}–{:.1} BPM, {} Marker",
                            "
Variable tempo: {:.1}–{:.1} BPM, {} markers",
                            lo,
                            hi,
                            t.grid.len()
                        ));
                    }
                    r.on_hover_text(hint);
                });
                row.col(|ui| {
                    if !t.key.is_empty() {
                        let c = match &mkey {
                            Some(k) => super::key_color(&t.key, Some(k)),
                            None => theme::TEXT,
                        };
                        ui.label(
                            RichText::new(super::key_text(&t.key, app.cfg.camelot))
                                .color(c)
                                .strong(),
                        );
                    }
                });
                row.col(|ui| {
                    ui.label(
                        RichText::new(widgets::format_duration(t.duration))
                            .monospace()
                            .color(dim),
                    );
                });
                row.col(|ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&t.genre).color(dim))
                            .truncate()
                            .selectable(false),
                    );
                });
                let resp = row.response();
                if resp.drag_started() {
                    resp.dnd_set_drag_payload(id);
                }
                if resp.clicked() {
                    action = Some(RowAction::Select(id));
                }
                if resp.double_clicked() {
                    action = Some(RowAction::LoadFree(id));
                }
                resp.context_menu(|ui| {
                    action = Some(RowAction::Select(id));
                    for d in 0..app.cfg.decks() {
                        if ui
                            .button(tf!("In Deck {} laden", "Load into deck {}", deck_letter(d)))
                            .clicked()
                        {
                            action = Some(RowAction::Load(d, id));
                            ui.close_menu();
                        }
                    }
                    if ui.button(tr("Als Nächstes spielen")).clicked() {
                        action = Some(RowAction::Automix(id, true));
                        ui.close_menu();
                    }
                    if ui.button(tr("Zur Automix-Liste hinzufügen")).clicked() {
                        action = Some(RowAction::Automix(id, false));
                        ui.close_menu();
                    }
                    ui.menu_button(tr("Zu Playlist/Crate hinzufügen"), |ui| {
                        if lists.is_empty() {
                            ui.label(tr("Noch keine Listen"));
                        }
                        for (lid, name) in &lists {
                            if ui.button(name).clicked() {
                                action = Some(RowAction::AddTo(*lid, id));
                                ui.close_menu();
                            }
                        }
                    });
                    if in_list && ui.button(tr("Aus dieser Liste entfernen")).clicked() {
                        action = Some(RowAction::RemoveFromList(id));
                        ui.close_menu();
                    }
                    if ui.button(tr("Stems vorberechnen und speichern")).clicked() {
                        action = Some(RowAction::ComputeStems(id));
                        ui.close_menu();
                    }
                    if stems_cached && ui.button(tr("Gespeicherte Stems löschen")).clicked() {
                        action = Some(RowAction::DeleteStems(id));
                        ui.close_menu();
                    }
                    if ui.button(tr("Neu analysieren")).clicked() {
                        action = Some(RowAction::Reanalyze(id));
                        ui.close_menu();
                    }
                    let lock_label = if grid_locked {
                        tr("Grid entsperren")
                    } else {
                        tr("Grid sperren")
                    };
                    if ui.button(lock_label).clicked() {
                        action = Some(RowAction::LockGrid(id, !grid_locked));
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button(tr("Aus der Sammlung entfernen")).clicked() {
                        action = Some(RowAction::Remove(id));
                        ui.close_menu();
                    }
                });
            });
        });
    if let Some(a) = action {
        match a {
            RowAction::Select(id) => app.browser.selected = Some(id),
            RowAction::Load(d, id) => {
                app.browser.selected = Some(id);
                app.load_track(d, id, ctx);
            }
            RowAction::LoadFree(id) => {
                app.browser.selected = Some(id);
                let sh = &app.engine.shared;
                let count = app.cfg.decks();
                let d = (0..count)
                    .find(|&d| app.decks[d].loaded.is_none())
                    .or_else(|| (0..count).find(|&d| !sh.deck_status[d].playing.get()))
                    .unwrap_or(0);
                app.load_track(d, id, ctx);
            }
            RowAction::Automix(id, next) => {
                app.automix_add(&[id], next);
                app.set_status(
                    if next {
                        tr("Kommt als Nächstes im Automix")
                    } else {
                        tr("Zur Automix-Liste hinzugefügt")
                    },
                    false,
                );
            }
            RowAction::AddTo(l, id) => {
                let _ = app.library.add_to_list(l, &[id]);
                app.invalidate_view();
            }
            RowAction::RemoveFromList(id) => {
                if let Source::List(l) = app.browser.source {
                    let _ = app.library.remove_from_list(l, &[id]);
                    app.invalidate_view();
                }
            }
            RowAction::ComputeStems(id) => {
                if let Some(t) = app.library.get(id).cloned() {
                    app.set_status(
                        tf!(
                            "Stems für „{}“ werden berechnet …",
                            "Computing stems for “{}” …",
                            t.title
                        ),
                        false,
                    );
                    app.stem_batch.queue(vec![t], app.stem_model());
                }
            }
            RowAction::DeleteStems(id) => {
                if let Some(t) = app.library.get(id).cloned() {
                    crate::stems_cache::remove(&t);
                    let _ = app.library.update(id, |t| t.stems_cached = false);
                }
            }
            RowAction::Reanalyze(id) => {
                if let Some(p) = app.library.get(id).map(|t| t.path.clone()) {
                    let opts = analysis::BpmOptions {
                        min_bpm: app.cfg.bpm_min,
                        ..Default::default()
                    };
                    app.analyzer.queue(id, p, opts, ctx);
                }
            }
            RowAction::LockGrid(id, lock) => {
                if app.library.set_grid_locked(id, lock).is_ok() {
                    app.set_status(
                        if lock {
                            tr("Grid gesperrt")
                        } else {
                            tr("Grid entsperrt")
                        },
                        false,
                    );
                }
            }
            RowAction::Remove(id) => {
                let _ = app.library.remove(&[id]);
                app.invalidate_view();
            }
        }
    }
}

enum RowAction {
    Automix(TrackId, bool),
    Select(TrackId),
    Load(usize, TrackId),
    LoadFree(TrackId),
    AddTo(u64, TrackId),
    RemoveFromList(TrackId),
    Reanalyze(TrackId),
    LockGrid(TrackId, bool),
    ComputeStems(TrackId),
    DeleteStems(TrackId),
    Remove(TrackId),
}
