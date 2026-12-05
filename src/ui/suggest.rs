//! Suggestions panel next to the track table: tracks that mix well after
//! the playing deck (same logic as the MCP tool `suggest_next_tracks`).
//! Computed only when the reference (deck, key, tempo, library) changes.

use eframe::egui::{self, vec2, RichText, Sense};
use library::TrackId;

use super::theme;
use crate::app::CrateDeckApp;
use crate::i18n::tr;
use crate::mcp_tools::{suggestions, Suggestion};
use crate::shortcuts::deck_letter;

/// What the cached suggestions were made for.
pub type SuggestKey = (usize, String, i64, u64, Vec<TrackId>);

/// Number of suggestions shown.
const SHOWN: usize = 30;

/// The reference deck: the playing deck with a track, else the deck of
/// the "matches" filter.
fn reference(app: &CrateDeckApp) -> Option<usize> {
    let st = &app.engine.shared.deck_status;
    (0..app.cfg.decks())
        .find(|&d| st[d].playing.get() && app.decks[d].loaded.is_some())
        .or_else(|| {
            let d = super::browser::compat_deck(app);
            app.decks[d].loaded.is_some().then_some(d)
        })
}

/// Draw the panel (call inside a right-hand area of the browser).
pub fn panel(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.horizontal(|ui| {
        super::widgets::caption(ui, tr("VORSCHLÄGE"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("×")
                .on_hover_text(tr("Schließen"))
                .clicked()
            {
                app.browser.show_suggest = false;
            }
        });
    });
    let Some(d) = reference(app) else {
        ui.label(
            RichText::new(tr(
                "Einen Track laden – dann erscheinen hier passende Tracks.",
            ))
            .size(11.5)
            .color(theme::TEXT_DIM),
        );
        return;
    };
    let loaded: Vec<TrackId> = (0..app.cfg.decks())
        .filter_map(|x| app.decks[x].loaded.as_ref().map(|t| t.id))
        .collect();
    let bpm = app.engine.shared.deck_status[d].bpm.get();
    let key: SuggestKey = (
        d,
        app.played_camelot(d).unwrap_or_default(),
        (bpm * 2.0).round() as i64,
        app.library.revision(),
        loaded,
    );
    if app.browser.suggest_cache.as_ref().map(|c| &c.0) != Some(&key) {
        let (_, _, found) = suggestions(app, d, 6.0, SHOWN);
        app.browser.suggest_cache = Some((key.clone(), found));
    }
    let found: Vec<Suggestion> = app
        .browser
        .suggest_cache
        .as_ref()
        .map(|c| c.1.clone())
        .unwrap_or_default();
    ui.label(
        RichText::new(tf!(
            "zu Deck {} · {} · {:.1} BPM",
            "for deck {} · {} · {:.1} BPM",
            deck_letter(d),
            if key.1.is_empty() {
                "–".to_string()
            } else {
                key.1.clone()
            },
            bpm
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    if found.is_empty() {
        ui.label(
            RichText::new(tr("Nichts Passendes in der Bibliothek"))
                .size(11.5)
                .color(theme::TEXT_DIM),
        );
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("suggest_scroll")
        .show(ui, |ui| {
            for s in &found {
                let Some(t) = app.library.get(s.id).cloned() else {
                    continue;
                };
                let selected = app.browser.selected == Some(t.id);
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click_and_drag());
                if selected || resp.hovered() {
                    ui.painter().rect_filled(rect, 3.0, theme::PANEL_HI);
                }
                let p = ui.painter();
                p.text(
                    rect.left_top() + vec2(4.0, 2.0),
                    egui::Align2::LEFT_TOP,
                    t.display_name(),
                    egui::FontId::proportional(12.0),
                    theme::TEXT,
                );
                p.text(
                    rect.left_top() + vec2(4.0, 18.0),
                    egui::Align2::LEFT_TOP,
                    format!(
                        "{:.1} · {} · {} {:+.1} %",
                        t.bpm,
                        if t.key.is_empty() { "–" } else { &t.key },
                        tr(s.reason),
                        s.tempo_change
                    ),
                    egui::FontId::proportional(10.5),
                    theme::TEXT_DIM,
                );
                if resp.clicked() {
                    app.browser.selected = Some(t.id);
                    app.browser.selection.set_single(t.id);
                }
                if resp.double_clicked() {
                    // Onto a deck that is not playing (the other side).
                    let free = (0..app.cfg.decks())
                        .find(|&x| x != d && !app.engine.shared.deck_status[x].playing.get());
                    if let Some(x) = free {
                        app.load_track(x, t.id, ctx);
                    }
                }
                if resp.drag_started() {
                    resp.dnd_set_drag_payload(t.id);
                }
                resp.on_hover_text(tr("Doppelklick: auf das freie Deck laden – ziehen: auf ein Deck oder in eine Liste"));
            }
        });
}
