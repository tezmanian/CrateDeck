//! Library browser: sources (collection, history, playlists, crates),
//! instant search and a virtualised, sortable track table that stays fast
//! with 50 000+ rows (only visible rows are laid out).

use crate::i18n::tr;
use eframe::egui::{self, vec2, Align, Layout, RichText, Sense, Stroke};
use egui_extras::{Column, TableBuilder};

use core_audio::NUM_DECKS;
use library::{ListKind, SortColumn, Source, TrackId};

use super::columns::{self, Col};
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
                        // A dragged row of the selection brings the whole selection.
                        let ids = app.action_targets(*t);
                        app.add_to_list(id, &ids);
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
                .small_button("×")
                .on_hover_text(tr("Suche leeren"))
                .clicked()
        {
            app.browser.query.clear();
        }
        let help = ui.small_button("?").on_hover_text(tr("Suchsyntax"));
        let help_id = egui::Id::new("search_help");
        if help.clicked() {
            ui.memory_mut(|m| m.toggle_popup(help_id));
        }
        egui::popup_below_widget(
            ui,
            help_id,
            &help,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(420.0);
                ui.label(RichText::new(tr("Suchsyntax")).strong());
                for (ex, what) in search_help() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(ex).monospace().color(theme::CUE));
                        ui.label(RichText::new(what).size(11.5).color(theme::TEXT_DIM));
                    });
                }
            },
        );
        if !app.browser.search_warnings.is_empty() {
            ui.label(RichText::new("⚠").color(theme::RED))
                .on_hover_text(app.browser.search_warnings.join("
"));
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
        let nm = app.files.now.missing.len();
        if (nm > 0 || app.browser.filter_missing)
            && ui
                .selectable_label(
                    app.browser.filter_missing,
                    tf!("Fehlende Dateien ({nm})", "Missing files ({nm})"),
                )
                .on_hover_text(tr("Nur Tracks, deren Datei nicht gefunden wird – Rechtsklick auf einen Track: Datei suchen"))
                .clicked()
        {
            app.browser.filter_missing = !app.browser.filter_missing;
        }
        if app.browser.selection.len() > 1 {
            ui.label(
                RichText::new(tf!(
                    "{} ausgewählt",
                    "{} selected",
                    app.browser.selection.len()
                ))
                .size(11.5)
                .color(theme::CUE),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(tr("📁 Ordner importieren …")).clicked() {
                super::import_folder_dialog(app, ctx);
            }
            let sel = app.browser.selected.filter(|_| !app.browser.selection.is_empty());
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

/// Header of a column: label (click sorts, drag moves the column).
/// Returns the response.
fn header_cell(app: &mut CrateDeckApp, ui: &mut egui::Ui, col: Col) -> egui::Response {
    let sort = col.sort();
    let active = sort.is_some_and(|s| app.browser.sort == s);
    let text = RichText::new(col.label())
        .strong()
        .size(12.0)
        .color(if active { theme::TEXT } else { theme::TEXT_DIM });
    let r = ui.add(egui::Label::new(text).sense(Sense::click_and_drag()));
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
        if let Some(s) = sort {
            if active {
                app.browser.ascending = !app.browser.ascending;
            } else {
                app.browser.sort = s;
                app.browser.ascending = true;
            }
        }
    }
    r
}

/// Right-click on the header: every column to switch on and off.
fn columns_menu(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(RichText::new(tr("Spalten")).strong());
    for c in Col::ALL {
        let mut on = app.cfg.browser_columns.iter().any(|x| x.id == c.id());
        let label = match c {
            Col::Index => tr("Nummer (#)"),
            Col::Loudness => tr("Lautheit (LUFS)"),
            _ => c.label(),
        };
        if ui.checkbox(&mut on, label).changed() {
            columns::toggle(&mut app.cfg.browser_columns, c);
        }
    }
    ui.separator();
    if ui.button(tr("Standardspalten")).clicked() {
        app.cfg.browser_columns = columns::default_columns();
        ui.close_menu();
    }
    ui.label(
        RichText::new(tr("Spaltenkopf ziehen: Reihenfolge · Rand ziehen: Breite"))
            .size(10.5)
            .color(theme::TEXT_DIM),
    );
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

/// Track colours offered in the menu (0xRRGGBB).
pub const TRACK_COLORS: [u32; 8] = [
    0xE5_3935, 0xFB_8C00, 0xFD_D835, 0x43_A047, 0x00_ACC1, 0x1E_88E5, 0x8E_24AA, 0xD8_1B60,
];

/// Five clickable stars. Returns a new rating when clicked (the same star
/// again clears it).
fn stars(ui: &mut egui::Ui, rating: u8) -> Option<u8> {
    let mut out = None;
    let (rect, resp) = ui.allocate_exact_size(vec2(5.0 * 14.0, 16.0), Sense::click());
    let hover = resp
        .hover_pos()
        .map(|p| (((p.x - rect.left()) / 14.0).floor() as u8 + 1).min(5));
    for k in 0..5u8 {
        let c = rect.left_center() + vec2(7.0 + k as f32 * 14.0, 0.0);
        let lit = hover.map_or(k < rating, |h| k < h);
        let col = if lit {
            theme::CUE
        } else {
            theme::TEXT_DIM.gamma_multiply(0.4)
        };
        let pts: Vec<egui::Pos2> = (0..10)
            .map(|i| {
                let a = std::f32::consts::PI * (i as f32 / 5.0) - std::f32::consts::FRAC_PI_2;
                let r = if i % 2 == 0 { 5.5 } else { 2.4 };
                c + vec2(r * a.cos(), r * a.sin())
            })
            .collect();
        // A star is not convex: fill it as five triangles from the centre.
        for i in 0..10 {
            let tri = vec![c, pts[i], pts[(i + 1) % 10]];
            ui.painter()
                .add(egui::Shape::convex_polygon(tri, col, Stroke::NONE));
        }
    }
    if resp.clicked() {
        if let Some(h) = hover {
            out = Some(if h == rating { 0 } else { h });
        }
    }
    out
}

fn date_label(secs: Option<u64>) -> String {
    match secs.filter(|s| *s > 0) {
        Some(s) => library::backup::date_of(s),
        None => "—".into(),
    }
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
    // Ctrl/Cmd+A selects everything shown (not while typing).
    if !ctx.wants_keyboard_input()
        && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A))
    {
        app.browser.selection.select_all(&view);
    }
    let row_h = 21.0;
    let mut action: Option<RowAction> = None;
    let in_list = matches!(app.browser.source, Source::List(_));
    let lists: Vec<(u64, String)> = app
        .library
        .lists()
        .iter()
        .map(|l| (l.id, l.name.clone()))
        .collect();
    let cols = columns::shown(&app.cfg.browser_columns);
    // The table keeps its widths per column set; a new order starts fresh
    // from the saved widths.
    let salt: String = cols
        .iter()
        .map(|(c, _)| c.id())
        .collect::<Vec<_>>()
        .join(",");
    let mut builder = TableBuilder::new(ui)
        .id_salt(salt)
        .striped(true)
        .resizable(true)
        .sense(Sense::click_and_drag())
        .cell_layout(Layout::left_to_right(Align::Center));
    let last = cols.len() - 1;
    for (i, (c, w)) in cols.iter().enumerate() {
        builder = builder.column(if i == last {
            Column::remainder().at_least(40.0).clip(true)
        } else {
            match c {
                Col::Deck | Col::Stems | Col::Cover | Col::Color | Col::Rating => {
                    Column::initial(*w).at_least(20.0)
                }
                _ => Column::initial(*w).at_least(30.0).clip(true),
            }
        });
    }
    builder = builder.min_scrolled_height(60.0);
    if let Some(i) = scroll_to {
        builder = builder.scroll_to_row(i, Some(Align::Center));
    }
    let mut header_rects: Vec<egui::Rect> = Vec::new();
    let mut drag: Option<(usize, bool)> = None; // (column, released)
    let mut menu_open = false;
    let files = app.files.now.clone();
    builder
        .header(22.0, |mut h| {
            for (k, (c, _)) in cols.iter().enumerate() {
                let (rect, _) = h.col(|ui| {
                    let r = header_cell(app, ui, *c);
                    if r.dragged() {
                        drag = Some((k, false));
                    }
                    if r.drag_stopped() {
                        drag = Some((k, true));
                    }
                    r.context_menu(|ui| {
                        menu_open = true;
                        columns_menu(app, ui);
                    });
                });
                header_rects.push(rect);
            }
        })
        .body(|body| {
            body.rows(row_h, view.len(), |mut row| {
                let i = row.index();
                let id = view[i];
                // A copy: the cells also use the app mutably (covers). Only the
                // visible rows are drawn, so this stays cheap.
                let Some(t) = app.library.get(id).cloned() else {
                    return;
                };
                let t = &t;
                let stems_cached = t.stems_cached;
                let grid_locked = t.grid_locked;
                let missing = files.missing.contains(&id);
                let offline = files.offline.contains(&id);
                row.set_selected(app.browser.selection.contains(id));
                let loaded_on: Option<usize> = (0..NUM_DECKS)
                    .find(|&d| app.decks[d].loaded.as_ref().is_some_and(|l| l.id == id));
                let dim = theme::TEXT_DIM;
                let main = if missing || offline { dim } else { theme::TEXT };
                let text = |ui: &mut egui::Ui, s: &str, c: egui::Color32| {
                    ui.add(
                        egui::Label::new(RichText::new(s).color(c))
                            .truncate()
                            .selectable(false),
                    );
                };
                for (c, _) in &cols {
                    row.col(|ui| match c {
                        Col::Index => {
                            ui.label(RichText::new(format!("{}", i + 1)).color(dim).size(11.5));
                        }
                        Col::Deck => {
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
                        }
                        Col::Stems => stem_cell(app, ui, t),
                        Col::Cover => {
                            let path = t.path.clone();
                            if !missing && !offline {
                                if let Some(tex) = app.covers.get(ctx, id, &path) {
                                    ui.add(egui::Image::new((tex, vec2(18.0, 18.0))));
                                }
                            }
                        }
                        Col::Color => {
                            if let Some(rgb) = t.color {
                                let (r, _) =
                                    ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                ui.painter().circle_filled(r.center(), 5.0, theme::rgb(rgb));
                            }
                        }
                        Col::Title => {
                            if offline {
                                ui.label(RichText::new("⏏").color(theme::CUE))
                                    .on_hover_text(tr("Laufwerk nicht verbunden"));
                            } else if missing {
                                ui.label(RichText::new("⚠").color(theme::RED))
                                    .on_hover_text(tr(
                                        "Datei nicht gefunden – Rechtsklick: Datei suchen",
                                    ));
                            }
                            text(ui, &t.title, main);
                        }
                        Col::Artist => text(ui, &t.artist, main),
                        Col::Album => text(ui, &t.album, dim),
                        Col::Genre => text(ui, &t.genre, dim),
                        Col::Comment => text(ui, &t.comment, dim),
                        Col::Bpm => {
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
                                library::GridSource::Manual => {
                                    (theme::LOOP, tr("Grid manuell korrigiert"))
                                }
                                library::GridSource::Imported => {
                                    (theme::TEXT_DIM, tr("Grid aus Rekordbox/Traktor übernommen"))
                                }
                                library::GridSource::Auto => (main, tr("Grid aus der Analyse")),
                            };
                            let r = ui.label(RichText::new(txt).monospace().color(col));
                            if t.grid_locked {
                                let (lr, _) =
                                    ui.allocate_exact_size(vec2(12.0, 16.0), egui::Sense::hover());
                                super::deck::paint_lock(
                                    ui.painter(),
                                    lr.center(),
                                    theme::TEXT_DIM,
                                    true,
                                );
                            }
                            let mut hint = if t.grid_locked {
                                format!("{src} · {}", tr("gesperrt"))
                            } else {
                                src.to_string()
                            };
                            if t.tempo_variable() {
                                let (lo, hi) = t.beat_grid().bpm_range();
                                hint.push_str(&tf!(
                                    "\nTempo variabel: {:.1}–{:.1} BPM, {} Marker",
                                    "\nVariable tempo: {:.1}–{:.1} BPM, {} markers",
                                    lo,
                                    hi,
                                    t.grid.len()
                                ));
                            }
                            r.on_hover_text(hint);
                        }
                        Col::Key => {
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
                        }
                        Col::Duration => {
                            ui.label(
                                RichText::new(widgets::format_duration(t.duration))
                                    .monospace()
                                    .color(dim),
                            );
                        }
                        Col::Year => {
                            if t.year > 0 {
                                ui.label(RichText::new(t.year.to_string()).color(dim));
                            }
                        }
                        Col::Rating => {
                            if let Some(r) = stars(ui, t.rating) {
                                action = Some(RowAction::Rate(id, r));
                            }
                        }
                        Col::Plays => {
                            ui.label(RichText::new(t.play_count.to_string()).color(dim));
                        }
                        Col::LastPlayed => {
                            ui.label(
                                RichText::new(date_label(t.last_played))
                                    .color(dim)
                                    .size(11.5),
                            );
                        }
                        Col::Added => {
                            ui.label(
                                RichText::new(date_label(Some(t.added)))
                                    .color(dim)
                                    .size(11.5),
                            );
                        }
                        Col::Format => {
                            let s = if t.bitrate > 0 {
                                format!("{} {}", t.file_format, t.bitrate)
                            } else {
                                t.file_format.clone()
                            };
                            ui.label(RichText::new(s).color(dim).size(11.5));
                        }
                        Col::Loudness => {
                            if let Some(l) = t.loudness {
                                ui.label(RichText::new(format!("{l:.1}")).monospace().color(dim));
                            }
                        }
                    });
                }
                let resp = row.response();
                if resp.drag_started() {
                    resp.dnd_set_drag_payload(id);
                }
                if resp.clicked() {
                    let m = ui_modifiers(ctx);
                    action = Some(RowAction::Click(id, m.shift, m.command));
                }
                if resp.double_clicked() {
                    action = Some(RowAction::LoadFree(id));
                }
                resp.context_menu(|ui| {
                    if !app.browser.selection.contains(id) {
                        action = Some(RowAction::Click(id, false, false));
                    }
                    let n = app.browser.selection.targets(&view, id).len().max(1);
                    if n > 1 {
                        ui.label(
                            RichText::new(tf!("{n} Tracks ausgewählt", "{n} tracks selected"))
                                .strong(),
                        );
                    }
                    if n == 1 {
                        for d in 0..app.cfg.decks() {
                            if ui
                                .button(tf!(
                                    "In Deck {} laden",
                                    "Load into deck {}",
                                    deck_letter(d)
                                ))
                                .clicked()
                            {
                                action = Some(RowAction::Load(d, id));
                                ui.close_menu();
                            }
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
                    if ui.button(tr("Tags bearbeiten …")).clicked() {
                        action = Some(RowAction::EditTags(id));
                        ui.close_menu();
                    }
                    ui.menu_button(tr("Farbe"), |ui| {
                        ui.horizontal(|ui| {
                            for c in TRACK_COLORS {
                                let (r, resp) =
                                    ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                                ui.painter().circle_filled(r.center(), 7.0, theme::rgb(c));
                                if resp.clicked() {
                                    action = Some(RowAction::Color(id, Some(c)));
                                    ui.close_menu();
                                }
                            }
                        });
                        if ui.button(tr("Keine Farbe")).clicked() {
                            action = Some(RowAction::Color(id, None));
                            ui.close_menu();
                        }
                    });
                    if ui.button(tr("Stems vorberechnen und speichern")).clicked() {
                        action = Some(RowAction::ComputeStems(id));
                        ui.close_menu();
                    }
                    if n == 1
                        && stems_cached
                        && ui.button(tr("Gespeicherte Stems löschen")).clicked()
                    {
                        action = Some(RowAction::DeleteStems(id));
                        ui.close_menu();
                    }
                    if ui.button(tr("Neu analysieren")).clicked() {
                        action = Some(RowAction::Reanalyze(id));
                        ui.close_menu();
                    }
                    if n == 1 {
                        let lock_label = if grid_locked {
                            tr("Grid entsperren")
                        } else {
                            tr("Grid sperren")
                        };
                        if ui.button(lock_label).clicked() {
                            action = Some(RowAction::LockGrid(id, !grid_locked));
                            ui.close_menu();
                        }
                    }
                    if missing {
                        ui.separator();
                        if ui.button(tr("Datei suchen …")).clicked() {
                            action = Some(RowAction::Locate(id));
                            ui.close_menu();
                        }
                        if ui
                            .button(tr("Ordner nach verschobenen Dateien durchsuchen …"))
                            .clicked()
                        {
                            action = Some(RowAction::SearchMoved);
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.button(tr("Aus der Bibliothek entfernen …")).clicked() {
                        action = Some(RowAction::Remove(id));
                        ui.close_menu();
                    }
                });
            });
        });
    // Column order: a header dropped on another column moves it there.
    if let Some((from, released)) = drag {
        app.browser.drag_col = Some(from);
        if let (true, Some(p)) = (released, ctx.pointer_latest_pos()) {
            if let Some(to) = header_rects
                .iter()
                .position(|r| p.x >= r.left() && p.x <= r.right())
            {
                columns::move_col(&mut app.cfg.browser_columns, from, to);
            }
            app.browser.drag_col = None;
        }
    }
    // Widths dragged by the user are kept (saved with the settings).
    if !ctx.input(|i| i.pointer.any_down()) && !menu_open {
        for (k, r) in header_rects.iter().enumerate().take(last) {
            if let Some(c) = app.cfg.browser_columns.get_mut(k) {
                let w = r.width() + 8.0;
                if (c.width - w).abs() > 1.5 {
                    c.width = w;
                }
            }
        }
    }
    if let Some(a) = action {
        run_action(app, a, &view, ctx);
    }
}

fn ui_modifiers(ctx: &egui::Context) -> egui::Modifiers {
    ctx.input(|i| i.modifiers)
}

fn run_action(app: &mut CrateDeckApp, a: RowAction, view: &[TrackId], ctx: &egui::Context) {
    let targets = |app: &CrateDeckApp, id: TrackId| app.browser.selection.targets(view, id);
    match a {
        RowAction::Click(id, shift, ctrl) => {
            app.browser.selection.click(view, id, shift, ctrl);
            app.browser.selected = Some(id);
        }
        RowAction::Load(d, id) => {
            app.browser.selection.set_single(id);
            app.browser.selected = Some(id);
            app.load_track(d, id, ctx);
        }
        RowAction::LoadFree(id) => {
            app.browser.selection.set_single(id);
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
            let ids = targets(app, id);
            let n = app.automix_add(&ids, next);
            app.set_status(
                if next {
                    tf!(
                        "{n} Tracks kommen als Nächstes im Automix",
                        "{n} tracks play next in Automix"
                    )
                } else {
                    tf!(
                        "{n} Tracks zur Automix-Liste hinzugefügt",
                        "{n} tracks added to Automix"
                    )
                },
                false,
            );
        }
        RowAction::AddTo(l, id) => {
            let ids = targets(app, id);
            app.add_to_list(l, &ids);
        }
        RowAction::RemoveFromList(id) => {
            if let Source::List(l) = app.browser.source {
                let ids = targets(app, id);
                let _ = app.library.remove_from_list(l, &ids);
                app.invalidate_view();
            }
        }
        RowAction::EditTags(id) => {
            let ids = targets(app, id);
            app.open_tag_editor(ids);
        }
        RowAction::Color(id, c) => {
            for t in targets(app, id) {
                let _ = app.library.update(t, |x| x.color = c);
            }
        }
        RowAction::Rate(id, r) => {
            let _ = app.library.update(id, |x| x.rating = r);
        }
        RowAction::ComputeStems(id) => {
            let ids = targets(app, id);
            app.stems_for(&ids);
        }
        RowAction::DeleteStems(id) => {
            if let Some(t) = app.library.get(id).cloned() {
                crate::stems_cache::remove(&t);
                let _ = app.library.update(id, |t| t.stems_cached = false);
            }
        }
        RowAction::Reanalyze(id) => {
            let ids = targets(app, id);
            app.analyse_tracks(&ids, ctx);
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
        RowAction::Locate(id) => app.locate_file(id),
        RowAction::SearchMoved => app.search_moved_files(),
        RowAction::Remove(id) => {
            app.browser.confirm_remove = Some(targets(app, id));
        }
    }
}

/// "Remove from the library?" confirmation.
pub fn remove_dialog(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some(ids) = app.browser.confirm_remove.clone() else {
        return;
    };
    let mut close = false;
    egui::Window::new(tr("Aus der Bibliothek entfernen?"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(tf!(
                "{} Tracks werden aus der Bibliothek, allen Playlists und Crates entfernt. Die Dateien bleiben auf der Festplatte.",
                "{} tracks are removed from the library, all playlists and crates. The files stay on disk.",
                ids.len()
            ));
            ui.horizontal(|ui| {
                if ui.button(tr("Entfernen")).clicked() {
                    app.remove_tracks(&ids);
                    close = true;
                }
                if ui.button(tr("Abbrechen")).clicked() {
                    close = true;
                }
            });
        });
    if close {
        app.browser.confirm_remove = None;
    }
}

enum RowAction {
    Automix(TrackId, bool),
    Click(TrackId, bool, bool),
    Load(usize, TrackId),
    LoadFree(TrackId),
    AddTo(u64, TrackId),
    RemoveFromList(TrackId),
    EditTags(TrackId),
    Color(TrackId, Option<u32>),
    Rate(TrackId, u8),
    Reanalyze(TrackId),
    LockGrid(TrackId, bool),
    ComputeStems(TrackId),
    DeleteStems(TrackId),
    Locate(TrackId),
    SearchMoved,
    Remove(TrackId),
}

/// Examples of the search syntax for the help popup.
fn search_help() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "sunrise",
            tr("Volltext: Titel, Artist, Album, Genre, Tonart, BPM, Kommentar, Datei"),
        ),
        ("bpm:120-128", tr("Tempo-Bereich (auch bpm:>=124, bpm:128)")),
        ("key:8A  key:8A~", tr("Tonart, mit ~ harmonisch passend")),
        (
            "genre:house",
            tr("Text in einem Feld: title, artist, album, genre, comment, file"),
        ),
        (
            "rating:>=4",
            tr("Bewertung (auch year:2020-2024, played:0, duration:>300)"),
        ),
        (
            "added:<30d",
            tr("in den letzten 30 Tagen hinzugefügt (h, d, w, m, y)"),
        ),
        ("lastplayed:>90d", tr("seit 90 Tagen nicht gespielt")),
        ("stems:ki", tr("Stems: ki, dsp, yes, no")),
        (
            "missing:yes",
            tr("Datei fehlt (offline:yes – Laufwerk nicht verbunden)"),
        ),
        ("-artist:xyz", tr("Minus schließt aus")),
        ("\"deep house\"", tr("Anführungszeichen für Leerzeichen")),
    ]
}
