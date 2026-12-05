//! Deck component: one reusable view for every deck, drawn mirrored for the
//! right-hand side (pitch fader always on the outer edge, like a controller).
//!
//! Layout, top to bottom:
//! * one header line: badge, title – artist, key, BPM, tempo, remaining time
//! * overview waveform with cue/hot-cue markers, elapsed time + bar counter
//! * transport (CUE, PLAY, SYNC/KEYLOCK, PFL/EJECT)
//! * a 2×4 pad grid with mode switches: Hot Cues, Loop, Stems, Beatjump
//! * stems as four mini channels (meter + mute) with a source badge

use crate::i18n::tr;
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, FontId, Layout, Rect, RichText, Sense, Stroke,
    StrokeKind,
};

use core_audio::Command;

use super::widgets::{self, ButtonStyle, Icon};
use super::{theme, waveform};
use crate::app::CrateDeckApp;
use crate::control::Ctl;
use crate::grid_edit::GridAction;
use crate::shortcuts::{deck_letter, Action, DeckAction};

/// Modes of the pad grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PadMode {
    /// Eight hot cues.
    #[default]
    HotCues,
    /// Auto loops 1/4 … 32 beats.
    Loop,
    /// Stem mutes and presets.
    Stems,
    /// Beat jumps −16 … +16.
    BeatJump,
    /// Manual beatgrid / BPM correction.
    Grid,
    /// Key shift −3 … +3 and Key Sync.
    Key,
    /// Sampler slots (two pages of 8).
    Sampler,
    /// Performance effects: Slip, Reverse, Censor, Brake, Spinback, Rolls.
    Fx,
}

impl PadMode {
    pub const ALL: [PadMode; 8] = [
        PadMode::HotCues,
        PadMode::Loop,
        PadMode::Fx,
        PadMode::Stems,
        PadMode::BeatJump,
        PadMode::Grid,
        PadMode::Key,
        PadMode::Sampler,
    ];
    fn label(self) -> &'static str {
        match self {
            PadMode::HotCues => "HOT CUE",
            PadMode::Loop => "LOOP",
            PadMode::Stems => "STEMS",
            PadMode::BeatJump => "JUMP",
            PadMode::Grid => "GRID",
            PadMode::Key => "KEY",
            PadMode::Sampler => "SAMPLER",
            PadMode::Fx => "FX",
        }
    }
}

/// Stem names and colours (vocals, drums, bass, melody).
const STEM_NAMES: [&str; 4] = ["V", "D", "B", "M"];
pub const STEM_LONG: [&str; 4] = ["Vocals", "Drums", "Bass", "Melodie"];
/// Colour of a stem.
pub fn stem_color(k: usize) -> Color32 {
    [
        Color32::from_rgb(236, 92, 160),
        Color32::from_rgb(250, 190, 60),
        Color32::from_rgb(80, 150, 255),
        Color32::from_rgb(110, 220, 150),
    ][k % 4]
}
/// Pink badge colour for AI stems.
pub const AI_PINK: Color32 = Color32::from_rgb(236, 92, 160);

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

/// Small padlock (closed or open), painted so it needs no icon font.
pub fn paint_lock(painter: &egui::Painter, center: egui::Pos2, color: Color32, closed: bool) {
    let body = egui::Rect::from_center_size(center + vec2(0.0, 2.5), vec2(9.0, 7.0));
    painter.rect_filled(body, 1.5, color);
    // Shackle: an arc above the body; open = lifted and shifted right.
    let lift = if closed { 0.0 } else { 2.0 };
    let shift = if closed { 0.0 } else { 2.5 };
    let c = pos2(center.x + shift, body.top() - lift);
    let r = 3.0;
    let pts: Vec<egui::Pos2> = (0..=12)
        .map(|i| {
            let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
            pos2(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect();
    let mut line = vec![pos2(c.x - r, body.top() + 0.5)];
    line.extend(pts);
    line.push(pos2(c.x + r, if closed { body.top() + 0.5 } else { c.y }));
    painter.add(egui::Shape::line(line, Stroke::new(1.6_f32, color)));
}

/// Format loop sizes like "1/4" or "8".
pub fn beats_label(b: f64) -> String {
    if b >= 1.0 {
        format!("{}", b as u32)
    } else {
        format!("1/{}", (1.0 / b).round() as u32)
    }
}

/// Badge text + colour for the stems of a deck ("KI · vorberechnet" …).
pub fn stem_badge(source: Option<&str>, progress: Option<f32>) -> Option<(String, Color32)> {
    if let Some(p) = progress {
        return Some((
            tf!("berechnet … {:.0} %", "computing … {:.0} %", p * 100.0),
            theme::CUE,
        ));
    }
    let s = source?;
    let ki = s.starts_with("KI");
    let pre = s.contains("gespeichert");
    let txt = format!(
        "{} · {}",
        if ki { tr("KI") } else { "DSP" },
        if pre { tr("vorberechnet") } else { "live" }
    );
    Some((txt, if ki { AI_PINK } else { theme::TEXT_DIM }))
}

/// A deck view. `mirrored` puts the pitch fader on the right.
pub struct DeckView {
    /// Deck index.
    pub deck: usize,
    /// Mirror the layout (right-hand deck).
    pub mirrored: bool,
}

/// Draw deck `d` (left decks normal, right decks mirrored).
/// Four-deck mode: switch a side between its two decks (A/C or B/D), like
/// the deck buttons on a controller. Each tab shows the deck's track, tempo
/// and play state, so the hidden deck stays in view. The same switch is used
/// by MIDI ("side left/right").
pub fn side_tabs(app: &mut CrateDeckApp, ui: &mut egui::Ui, side: usize) {
    let w = ui.available_width();
    let active = app.ctl.side_deck(side);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for d in [side, side + 2] {
            let st = &app.engine.shared.deck_status[d];
            let color = theme::deck_color(d);
            let (rect, resp) = ui.allocate_exact_size(vec2((w - 4.0) / 2.0, 20.0), Sense::click());
            let on = d == active;
            let p = ui.painter();
            p.rect_filled(
                rect,
                4.0,
                if on {
                    color.gamma_multiply(0.28)
                } else if resp.hovered() {
                    theme::BUTTON_HOVER
                } else {
                    theme::BUTTON
                },
            );
            if on {
                p.rect_stroke(rect, 4.0, Stroke::new(1.5_f32, color), StrokeKind::Inside);
            }
            let badge = Rect::from_min_size(rect.min + vec2(3.0, 2.0), vec2(16.0, 16.0));
            p.rect_filled(badge, 3.0, color);
            p.text(
                badge.center(),
                Align2::CENTER_CENTER,
                deck_letter(d),
                theme::semibold(11.0),
                theme::BG,
            );
            // Play dot (painted – no glyph needed).
            if st.playing.get() {
                p.circle_filled(pos2(badge.right() + 8.0, rect.center().y), 3.5, theme::PLAY);
            }
            let info = match app.decks[d].loaded.as_ref() {
                Some(t) => {
                    let bpm = st.bpm.get();
                    if bpm > 0.0 {
                        format!("{}  {bpm:.1}", t.title)
                    } else {
                        t.title.clone()
                    }
                }
                None => tr("leer").to_string(),
            };
            let text_rect =
                Rect::from_min_max(pos2(badge.right() + 16.0, rect.top()), rect.right_bottom());
            let galley = p.layout(
                info,
                FontId::proportional(11.5),
                if on { theme::TEXT } else { theme::TEXT_DIM },
                text_rect.width() - 4.0,
            );
            let row = galley.size().y.min(14.0);
            p.with_clip_rect(text_rect).galley(
                pos2(text_rect.left(), rect.center().y - row * 0.5),
                galley,
                theme::TEXT,
            );
            if resp
                .on_hover_text(tf!(
                    "Deck {} anzeigen (Controller-Seite umschalten)",
                    "Show deck {} (switch the controller side)",
                    deck_letter(d)
                ))
                .clicked()
                && !on
            {
                app.ctl.toggle_side(side);
            }
        }
    });
}

pub fn deck_panel(app: &mut CrateDeckApp, ui: &mut egui::Ui, d: usize, ctx: &egui::Context) {
    DeckView {
        deck: d,
        mirrored: d % 2 == 1,
    }
    .show(app, ui, ctx);
}

impl DeckView {
    /// Draw the deck into the available space.
    pub fn show(&self, app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
        let d = self.deck;
        let color = theme::deck_color(d);
        let frame = egui::Frame::new()
            .fill(theme::PANEL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .corner_radius(6)
            .inner_margin(egui::Margin::same(8));
        let inner = frame.show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.spacing_mut().item_spacing.y = 5.0;
            self.header(app, ui);
            self.overview(app, ui);
            let avail = ui.available_size();
            let pitch_w = 66.0;
            ui.horizontal_top(|ui| {
                if !self.mirrored {
                    pitch_column(app, ui, d, pitch_w, avail.y);
                }
                let w = (ui.available_width() - if self.mirrored { pitch_w + 8.0 } else { 0.0 })
                    .max(200.0);
                ui.allocate_ui_with_layout(vec2(w, avail.y), Layout::top_down(Align::Min), |ui| {
                    let ctl = app.ctl.clone();
                    transport(app, ui, d, &ctl);
                    pads(app, ui, d, &ctl);
                    stem_channels(app, ui, d);
                });
                if self.mirrored {
                    pitch_column(app, ui, d, pitch_w, avail.y);
                }
            });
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

    /// Single header line: badge, title – artist | key, BPM, tempo, remaining.
    fn header(&self, app: &mut CrateDeckApp, ui: &mut egui::Ui) {
        let d = self.deck;
        let sh = app.engine.shared.clone();
        let st = &sh.deck_status[d];
        let color = theme::deck_color(d);
        let loaded = app.decks[d].loaded.clone();
        // Played key of the other deck (key shift and tempo included).
        let other_key = app.other_played_camelot(d);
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
            // Cover of the loaded track (loaded in the background).
            let cover_path = loaded
                .as_ref()
                .and_then(|t| app.library.get(t.id).map(|x| (x.id, x.path.clone())));
            if let Some((id, path)) = cover_path {
                if let Some(tex) = app.covers.get(ui.ctx(), id, &path) {
                    ui.add(egui::Image::new((tex, vec2(24.0, 24.0))).corner_radius(3));
                }
            }
            let right_w = 266.0;
            let text_w = (ui.available_width() - right_w).max(60.0);
            ui.allocate_ui_with_layout(
                vec2(text_w, 24.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let text = match &loaded {
                        Some(t) => {
                            let mut job = egui::text::LayoutJob::default();
                            job.append(
                                &t.title,
                                0.0,
                                egui::TextFormat::simple(theme::semibold(15.0), theme::TEXT),
                            );
                            if !t.artist.is_empty() {
                                job.append(
                                    &format!("  {}", t.artist),
                                    0.0,
                                    egui::TextFormat::simple(
                                        FontId::proportional(13.0),
                                        theme::TEXT_DIM,
                                    ),
                                );
                            }
                            job
                        }
                        None => {
                            let msg = app.decks[d]
                                .loading
                                .clone()
                                .map(|l| tf!("Lade {l} …", "Loading {l} …"))
                                .unwrap_or_else(|| {
                                    tr("Kein Track – aus der Bibliothek hierher ziehen").into()
                                });
                            let mut job = egui::text::LayoutJob::default();
                            job.append(
                                &msg,
                                0.0,
                                egui::TextFormat::simple(
                                    FontId::proportional(13.5),
                                    theme::TEXT_DIM,
                                ),
                            );
                            job
                        }
                    };
                    ui.add(egui::Label::new(text).truncate());
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Remaining time (red in the last 30 s).
                let pos = app.decks[d].disp_pos;
                let dur = st.duration.get();
                let remaining = (dur - pos).max(0.0);
                let warn = loaded.is_some() && remaining < 30.0 && st.playing.get();
                ui.label(
                    RichText::new(format!("-{}", widgets::format_time(remaining)))
                        .size(14.0)
                        .monospace()
                        .color(if warn { theme::RED } else { theme::TEXT_DIM }),
                );
                let tempo = (st.tempo.get() - 1.0) * 100.0;
                ui.label(
                    RichText::new(format!("{tempo:+.1}%"))
                        .size(11.5)
                        .monospace()
                        .color(theme::TEXT_DIM),
                );
                let bpm = st.bpm.get();
                if let Some(mut text) = app.decks[d].bpm_edit.take() {
                    // Typed BPM of the track (grid tempo, without pitch).
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .font(theme::semibold(17.0))
                            .desired_width(70.0)
                            .id(egui::Id::new(("bpm_edit", d))),
                    );
                    r.request_focus();
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if enter {
                        match analysis::grid::parse_bpm(&text) {
                            Some(v) => app.grid_action_status(d, GridAction::SetBpm(v)),
                            None => app.set_status(
                                tr("Ungültige BPM – bitte eine Zahl zwischen 20 und 400"),
                                true,
                            ),
                        }
                    } else if !esc && !r.lost_focus() {
                        app.decks[d].bpm_edit = Some(text);
                    }
                } else if let Some(mut text) = app.decks[d].tempo_edit.take() {
                    // Target BPM: the pitch is set so the deck plays at it.
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .font(theme::semibold(17.0))
                            .desired_width(70.0)
                            .text_color(color)
                            .id(egui::Id::new(("tempo_edit", d))),
                    );
                    r.request_focus();
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if enter {
                        match analysis::grid::parse_bpm(&text) {
                            Some(v) => match app.set_target_bpm(d, v) {
                                Ok(()) => {}
                                Err(Some(range)) => app.decks[d].range_prompt = Some((v, range)),
                                Err(None) => app.set_status(
                                    tr("Ziel-BPM mit dem Pitch-Fader nicht erreichbar"),
                                    true,
                                ),
                            },
                            None => app.set_status(
                                tr("Ungültige BPM – bitte eine Zahl zwischen 20 und 400"),
                                true,
                            ),
                        }
                    } else if !esc && !r.lost_focus() {
                        app.decks[d].tempo_edit = Some(text);
                    }
                } else {
                    let grid_mode = app.decks[d].pad_mode == PadMode::Grid;
                    let r = ui
                        .add(
                            egui::Label::new(
                                RichText::new(if bpm > 0.0 {
                                    format!("{bpm:.2}")
                                } else {
                                    "—.—".into()
                                })
                                .font(theme::semibold(20.0))
                                .color(if st.sync.get() {
                                    color
                                } else {
                                    theme::TEXT
                                }),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_text({
                            let mut h = if grid_mode {
                                tr("Klick: BPM des Tracks (Beatgrid) eingeben").to_string()
                            } else {
                                tr("Doppelklick: Ziel-BPM eingeben (Pitch wird gesetzt)").to_string()
                            };
                            if let Some(t) = loaded.as_ref().filter(|t| t.grid.is_variable()) {
                                let (lo, hi) = t.grid.bpm_range();
                                h.push('\n');
                                h.push_str(&tf!(
                                    "Tempo variabel: {:.1}–{:.1} BPM ({} Marker), angezeigt wird das Tempo an der Abspielposition",
                                    "Variable tempo: {:.1}–{:.1} BPM ({} markers), the tempo at the play position is shown",
                                    lo,
                                    hi,
                                    t.grid.markers.len()
                                ));
                            }
                            h
                        });
                    if r.double_clicked() && !grid_mode && bpm > 0.0 {
                        app.decks[d].tempo_edit = Some(format!("{bpm:.2}"));
                    } else if r.clicked() && grid_mode {
                        if let Some(t) = &loaded {
                            // Tempo of the section at the play position.
                            let local = t.grid.bpm_at(app.decks[d].disp_pos);
                            app.decks[d].bpm_edit = Some(if local > 0.0 {
                                format!("{local:.2}")
                            } else {
                                String::new()
                            });
                        }
                    }
                }
                // Difference to the sync master (manual beatmatching).
                if let Some(diff) = app.bpm_to_reference(d).filter(|x| x.abs() < 50.0) {
                    let r = app.beat_reference(d).unwrap_or(0);
                    let on = diff.abs() < 0.005;
                    ui.label(
                        RichText::new(format!("{diff:+.2}"))
                            .size(11.5)
                            .monospace()
                            .color(if on { theme::LOOP } else { theme::TEXT_DIM }),
                    )
                    .on_hover_text(tf!(
                        "BPM-Abweichung zu Deck {}",
                        "BPM difference to deck {}",
                        deck_letter(r)
                    ));
                }
                range_prompt(app, ui.ctx(), d);
                if loaded.is_some() && app.grid_locked(d) {
                    let (r, _) = ui.allocate_exact_size(vec2(12.0, 20.0), Sense::hover());
                    paint_lock(ui.painter(), r.center(), theme::TEXT_DIM, true);
                    ui.interact(r, egui::Id::new(("grid_lock_icon", d)), Sense::hover())
                        .on_hover_text(tr("Grid gesperrt"));
                }
                if let Some(pk) = app.played_key(d) {
                    // Chip: analysed key + shift ("9A +1"), coloured by the
                    // *played* key against the other deck's played key.
                    let shift = app.ctl.key_shift(d);
                    let played = pk.played.camelot_string();
                    let kc = super::key_color(&played, other_key.as_deref());
                    let txt = crate::key_shift::chip_text(&pk, shift, app.cfg.camelot);
                    let text_col = if shift.abs() >= crate::key_shift::KEY_SHIFT_WARN {
                        theme::CUE
                    } else {
                        kc
                    };
                    let r = egui::Frame::new()
                        .fill(kc.gamma_multiply(0.18))
                        .stroke(Stroke::new(1.0_f32, kc))
                        .corner_radius(3)
                        .inner_margin(egui::Margin::symmetric(5, 0))
                        .show(ui, |ui| {
                            ui.label(RichText::new(txt).size(12.0).strong().color(text_col))
                        })
                        .response
                        .interact(Sense::click());
                    let r = r.on_hover_text(format!(
                        "{}\n{}",
                        crate::key_shift::played_tooltip(&pk),
                        tr("Klick: Key Shift · Mausrad: ±1 Halbton · grün: passt zum anderen Deck")
                    ));
                    if r.hovered() {
                        let s = ui.input(|i| i.raw_scroll_delta.y);
                        if s != 0.0 {
                            app.ctl.key_step(d, if s > 0.0 { 1 } else { -1 });
                        }
                    }
                    let popup = egui::Id::new(("key_popup", d));
                    if r.clicked() {
                        ui.memory_mut(|m| m.toggle_popup(popup));
                    }
                    egui::popup_below_widget(
                        ui,
                        popup,
                        &r,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.set_min_width(150.0);
                            ui.label(RichText::new("Key Shift").strong());
                            ui.horizontal(|ui| {
                                if ui.button("−").clicked() {
                                    app.ctl.key_step(d, -1);
                                }
                                ui.label(
                                    RichText::new(format!("{:+}", app.ctl.key_shift(d)))
                                        .monospace()
                                        .size(14.0),
                                );
                                if ui.button("+").clicked() {
                                    app.ctl.key_step(d, 1);
                                }
                                if ui.button(tr("Reset")).clicked() {
                                    app.ctl.set_key_shift(d, 0);
                                }
                            });
                            if ui.button("KEY SYNC").clicked() {
                                app.key_sync_status(d);
                            }
                            if let Some(pk) = app.played_key(d) {
                                ui.label(
                                    RichText::new(crate::key_shift::played_tooltip(&pk))
                                        .size(11.0)
                                        .color(theme::TEXT_DIM),
                                );
                            }
                        },
                    );
                }
            });
        });
    }

    /// Overview waveform plus elapsed time and bar counter.
    fn overview(&self, app: &mut CrateDeckApp, ui: &mut egui::Ui) {
        let d = self.deck;
        let sh = app.engine.shared.clone();
        let st = &sh.deck_status[d];
        let color = theme::deck_color(d);
        let loaded = app.decks[d].loaded.clone();
        let mut wst = waveform::WaveState::from_status(st);
        wst.pos = app.decks[d].disp_pos;
        wst.mix = app.mix_marks(d);
        if let Some(t) = loaded.as_ref().and_then(|l| app.library.get(l.id)) {
            wst.phrases = t
                .phrases
                .iter()
                .map(|p| (p.start, p.end, library::extras::phrase_color(p.kind)))
                .collect();
            wst.vocals = t.vocals.clone().unwrap_or_default();
        }
        let colors = app.hot_colors[d];
        if let Some(s) = waveform::overview(
            ui,
            40.0,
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
        ui.horizontal(|ui| {
            let pos = app.decks[d].disp_pos;
            ui.label(
                RichText::new(widgets::format_time(pos))
                    .size(13.0)
                    .monospace(),
            );
            let beat_no = loaded
                .as_ref()
                .and_then(|t| (!t.grid.is_empty()).then(|| t.grid.beat_at(pos).floor() as i64));
            if let Some(b) = beat_no.filter(|b| *b >= 0) {
                ui.label(
                    RichText::new(format!("{}.{}", b / 4 + 1, b % 4 + 1))
                        .size(12.0)
                        .monospace()
                        .color(theme::TEXT_DIM),
                );
            }
            // Bar fills up beat by beat (calm, no flashing).
            let (r, _) = ui.allocate_exact_size(vec2(4.0 * 14.0, 8.0), Sense::hover());
            let in_bar = beat_no.map(|b| b.rem_euclid(4) as usize);
            for i in 0..4 {
                let br =
                    Rect::from_min_size(pos2(r.left() + i as f32 * 14.0, r.top()), vec2(11.0, 6.0));
                let fill = match in_bar {
                    Some(cur) if i < cur => color.gamma_multiply(0.45),
                    Some(cur) if i == cur => color,
                    _ => theme::TRACK,
                };
                ui.painter().rect_filled(br, 2.0, fill);
            }
            // Performance states that change what is heard.
            let p = &sh.decks[d];
            if p.slip.get() {
                let running = st.slip_position.get() >= 0.0;
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new("SLIP")
                                .size(10.5)
                                .strong()
                                .color(if running { theme::BG } else { theme::CUE })
                                .background_color(if running {
                                    theme::CUE
                                } else {
                                    Color32::TRANSPARENT
                                }),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_text(tr("Slip an – Klick: aus"))
                    .clicked()
                {
                    p.slip.set(false);
                }
            }
            if st.reverse.get() {
                ui.label(
                    RichText::new(if st.censor.get() { "CENSOR" } else { "REV" })
                        .size(10.5)
                        .strong()
                        .color(theme::RED),
                );
            }
            if st.leader.get() {
                ui.label(RichText::new(tr("MASTER")).size(10.5).strong().color(color));
            } else {
                phase_meter(app, ui, d);
            }
            link_button(app, ui, d);
        });
    }
}

/// Small chain link (two interlocked rings), painted so it needs no icon font.
pub fn paint_link(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let s = Stroke::new(1.6_f32, color);
    for dx in [-2.6, 2.6] {
        let r = Rect::from_center_size(center + vec2(dx, 0.0), vec2(8.0, 5.0));
        painter.rect_stroke(r, 2.5, s, StrokeKind::Middle);
    }
}

/// Mix Point Link: on the playing deck it links its mix-out with the mix-in
/// of the other deck; while a link runs both decks show it with the beats
/// until the start. Right-click: "transition like Automix".
fn link_button(app: &mut CrateDeckApp, ui: &mut egui::Ui, d: usize) {
    let st = &app.engine.shared.deck_status[d];
    let link = app.mix_link.filter(|l| l.from == d || l.to == d);
    let (label, active, hint) = match link {
        Some(l) => {
            let left = app.link_beats_left().unwrap_or(0.0).ceil();
            let label = if l.from == d {
                format!("→ {}  {left:.0}", deck_letter(l.to))
            } else {
                format!("← {}  {left:.0}", deck_letter(l.from))
            };
            (
                label,
                true,
                tr("Link aktiv – Beats bis zum Start. Klick: aufheben"),
            )
        }
        None => {
            // Only on a playing deck with somewhere to link to.
            let Some(to) = app
                .link_target(d)
                .filter(|_| st.playing.get() && app.mix_link.is_none())
            else {
                return;
            };
            (
                format!("LINK {}", deck_letter(to)),
                false,
                tr("Mix Point Link: das andere Deck startet am Mix-Out dieses Tracks taktgenau und gesynct auf seinem Mix-In (Fader bleiben beim DJ). Rechtsklick: Übergang wie Automix"),
            )
        }
    };
    let w = 22.0 + 7.0 * label.chars().count() as f32;
    let r = widgets::dj_button(
        ui,
        &format!("     {label}"),
        vec2(w, 16.0),
        ButtonStyle {
            color: super::automix_ui::AUTOMIX,
            active,
            text_size: 10.0,
        },
    )
    .on_hover_text(hint);
    paint_link(
        ui.painter(),
        r.rect.left_center() + vec2(10.0, 0.0),
        if active {
            theme::BG
        } else {
            super::automix_ui::AUTOMIX
        },
    );
    if r.clicked() {
        app.toggle_link(d);
    }
    r.context_menu(|ui| {
        if ui
            .checkbox(
                &mut app.cfg.link_transition,
                tr("Übergang wie Automix (Fader und EQ automatisch)"),
            )
            .changed()
            && !app.demo_mode
        {
            app.cfg.save();
        }
    });
}

/// "Range too small – switch to ±16 %?" after typing a target BPM.
fn range_prompt(app: &mut CrateDeckApp, ctx: &egui::Context, d: usize) {
    let Some((target, range)) = app.decks[d].range_prompt else {
        return;
    };
    let mut close = false;
    egui::Window::new(tr("Pitch-Bereich zu klein"))
        .id(egui::Id::new(("range_prompt", d)))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.label(tf!(
                "Deck {}: {:.2} BPM liegen außerhalb des Pitch-Bereichs. Bereich zu klein – auf ±{:.0} % umschalten?",
                "Deck {}: {:.2} BPM are outside the pitch range. Range too small – switch to ±{:.0} %?",
                deck_letter(d),
                target,
                range * 100.0
            ));
            ui.horizontal(|ui| {
                if ui
                    .button(tf!(
                        "Auf ±{:.0} % umschalten",
                        "Switch to ±{:.0} %",
                        range * 100.0
                    ))
                    .clicked()
                {
                    app.set_target_bpm_with_range(d, target, range);
                    close = true;
                }
                if ui.button(tr("Abbrechen")).clicked() {
                    close = true;
                }
            });
        });
    if close {
        app.decks[d].range_prompt = None;
    }
}

/// Phase of the deck against its reference (sync master): a small bar from
/// the centre, right = ahead, left = behind (±½ beat at the ends).
fn phase_meter(app: &CrateDeckApp, ui: &mut egui::Ui, d: usize) {
    let Some((phase, r)) = app.phase_to_reference(d) else {
        return;
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(90.0, 8.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2.0, theme::TRACK);
    let cx = rect.center().x;
    let x = cx + (phase as f32 * 2.0).clamp(-1.0, 1.0) * rect.width() * 0.5;
    let c = match phase.abs() {
        a if a < 0.02 => theme::LOOP,
        a if a < 0.1 => theme::CUE,
        _ => theme::RED,
    };
    p.rect_filled(
        Rect::from_min_max(
            pos2(cx.min(x), rect.top()),
            pos2(cx.max(x).max(cx.min(x) + 2.0), rect.bottom()),
        ),
        1.0,
        c,
    );
    p.line_segment(
        [pos2(cx, rect.top() - 1.0), pos2(cx, rect.bottom() + 1.0)],
        Stroke::new(1.0_f32, theme::TEXT_DIM),
    );
    let ms = app.decks[d]
        .loaded
        .as_ref()
        .map(|l| {
            let local = l.grid.bpm_at(app.decks[d].disp_pos).max(1.0);
            phase * 60_000.0 / (local * app.engine.shared.deck_status[d].tempo.get().max(0.01))
        })
        .unwrap_or(0.0);
    resp.on_hover_text(tf!(
        "Phase zu Deck {}: {:+.0} ms ({:+.2} Beat) – rechts = voraus",
        "Phase to deck {}: {:+.0} ms ({:+.2} beat) – right = ahead",
        deck_letter(r),
        ms,
        phase
    ));
}

fn small(color: Color32, active: bool) -> ButtonStyle {
    ButtonStyle {
        color,
        active,
        text_size: 11.0,
    }
}

fn transport(app: &mut CrateDeckApp, ui: &mut egui::Ui, d: usize, ctl: &Ctl) {
    let sh = app.engine.shared.clone();
    let st = &sh.deck_status[d];
    let p = &sh.decks[d];
    let color = theme::deck_color(d);
    let w = ui.available_width();
    ui.horizontal(|ui| {
        let bw = ((w - 3.0 * 6.0) / 4.0).clamp(54.0, 110.0);
        let cue = widgets::transport_button(
            ui,
            Icon::Cue,
            vec2(bw, 44.0),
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
            vec2(bw, 44.0),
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
            ui.spacing_mut().item_spacing.y = 2.0;
            let sync = st.sync.get();
            let r = widgets::dj_button(ui, "SYNC", vec2(bw, 21.0), small(color, sync))
                .on_hover_text(tr(
                "Tempo und Phase an das andere Deck angleichen – Rechtsklick: Sync-Master wählen",
            ));
            if r.clicked() {
                app.engine.send(Command::SetSync { deck: d, on: !sync });
            }
            r.context_menu(|ui| {
                if ui
                    .button(tf!(
                        "Deck {} als Sync-Master festlegen",
                        "Make deck {} the sync master",
                        deck_letter(d)
                    ))
                    .clicked()
                {
                    app.engine.send(Command::SetMaster(Some(d)));
                    ui.close_menu();
                }
                if ui
                    .button(tr("Sync-Master automatisch (zuerst gestartetes Deck)"))
                    .clicked()
                {
                    app.engine.send(Command::SetMaster(None));
                    ui.close_menu();
                }
            });
            let kl = p.keylock.get();
            if widgets::dj_button(ui, "KEYLOCK", vec2(bw, 21.0), small(theme::CUE, kl))
                .on_hover_text(tr("Tonhöhe bei Tempoänderung beibehalten"))
                .clicked()
            {
                p.keylock.toggle();
            }
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let pfl = p.pfl.get();
            if widgets::dj_button(ui, "🎧 CUE", vec2(bw, 21.0), small(theme::CUE, pfl))
                .on_hover_text(tr("Im Kopfhörer vorhören"))
                .clicked()
            {
                p.pfl.toggle();
            }
            if widgets::dj_button(ui, "⏏ EJECT", vec2(bw, 21.0), small(theme::TEXT_DIM, false))
                .clicked()
            {
                if st.playing.get() {
                    app.set_status(tr("Deck spielt – zum Auswerfen erst stoppen"), true);
                } else {
                    app.engine.send(Command::Eject(d));
                    app.decks[d].loaded = None;
                }
            }
        });
    });
}

/// Draw one pad. `fill` = lit colour (None = unlit outline in `accent`).
fn pad(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    label: &str,
    accent: Color32,
    lit: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    if lit {
        let c = if resp.hovered() {
            accent
        } else {
            accent.gamma_multiply(0.85)
        };
        painter.rect_filled(rect, 5.0, c);
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            theme::semibold(13.0),
            theme::BG,
        );
    } else {
        painter.rect_filled(
            rect,
            5.0,
            if resp.hovered() {
                theme::BUTTON_HOVER
            } else {
                theme::BUTTON
            },
        );
        painter.rect_stroke(
            rect,
            5.0,
            Stroke::new(1.0_f32, accent.gamma_multiply(0.5)),
            StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(12.5),
            accent.gamma_multiply(0.8),
        );
    }
    resp
}

/// Press/release of the primary mouse button on a pad (right-click is
/// left to the pad's own menu).
fn primary_momentary(ui: &egui::Ui, resp: &egui::Response, held: &mut bool) -> Option<bool> {
    let down = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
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

/// A loop-roll pad: press starts the roll, release ends it.
fn roll_pad(
    app: &mut CrateDeckApp,
    ui: &egui::Ui,
    r: &egui::Response,
    d: usize,
    i: usize,
    beats: f64,
) {
    match primary_momentary(ui, r, &mut app.decks[d].pad_held[i]) {
        Some(true) => {
            app.decks[d].roll_beats = beats;
            app.engine.send(Command::LoopRoll {
                deck: d,
                beats,
                on: true,
            });
        }
        Some(false) => {
            app.engine.send(Command::LoopRoll {
                deck: d,
                beats: app.decks[d].roll_beats,
                on: false,
            });
        }
        None => {}
    }
}

/// One pad of the FX mode: SLIP, REVERSE, CENSOR, BRAKE / SPINBACK and
/// three short loop rolls.
fn fx_pad(app: &mut CrateDeckApp, ui: &mut egui::Ui, d: usize, i: usize, size: egui::Vec2) {
    let sh = app.engine.shared.clone();
    let st = &sh.deck_status[d];
    let p = &sh.decks[d];
    let has_track = app.decks[d].loaded.is_some();
    const ROLLS: [f64; 3] = [1.0 / 16.0, 0.125, 0.25];
    match i {
        0 => {
            let on = p.slip.get();
            if pad(ui, size, "SLIP", theme::CUE, on)
                .on_hover_text(tr(
                    "Slip: Scratch, Loop, gehaltener Hot Cue und Reverse lassen den Track im Hintergrund weiterlaufen – danach geht es im Takt weiter",
                ))
                .clicked()
            {
                app.ctl.perform(Action::Deck(d, DeckAction::Slip), true);
            }
        }
        1 => {
            let on = st.reverse.get() && !st.censor.get();
            if pad(ui, size, "REVERSE", theme::LOOP, on)
                .on_hover_text(tr(
                    "Reverse: rückwärts im gleichen Tempo (nochmal: vorwärts)",
                ))
                .clicked()
                && has_track
            {
                app.ctl.perform(Action::Deck(d, DeckAction::Reverse), true);
            }
        }
        2 => {
            let held = app.decks[d].pad_held[i];
            let r = pad(ui, size, "CENSOR", theme::RED, held || st.censor.get()).on_hover_text(tr(
                "Censor: gedrückt halten spielt rückwärts, beim Loslassen geht es im Takt weiter",
            ));
            if let Some(on) = primary_momentary(ui, &r, &mut app.decks[d].pad_held[i]) {
                app.ctl.perform(Action::Deck(d, DeckAction::Censor), on);
            }
        }
        3 | 4 => {
            let back = i == 4;
            let label = if back { "SPINBACK" } else { "BRAKE" };
            let lit = st.braking.get() && app.decks[d].last_brake_back == back;
            let len = crate::config::brake_label(app.cfg.brake_len, app.cfg.brake_in_beats);
            if pad(ui, size, label, theme::DECK_B, lit)
                .on_hover_text(if back {
                    tf!(
                        "Spinback: kurz schnell rückwärts, dann Stopp ({len})",
                        "Spinback: a quick spin backwards, then stop ({len})"
                    )
                } else {
                    tf!(
                        "Brake: bremst bis zum Stillstand wie ein Plattenspieler ({len})",
                        "Brake: slows down to a stop like a turntable ({len})"
                    )
                })
                .clicked()
            {
                app.decks[d].last_brake_back = back;
                let a = if back {
                    DeckAction::Spinback
                } else {
                    DeckAction::Brake
                };
                app.ctl.perform(Action::Deck(d, a), true);
            }
        }
        _ => {
            let b = ROLLS[i - 5];
            let held = app.decks[d].pad_held[i];
            let r = pad(
                ui,
                size,
                &format!("ROLL {}", beats_label(b)),
                theme::LOOP,
                held,
            )
            .on_hover_text(tr(
                "Loop-Roll: gedrückt halten, beim Loslassen läuft der Track im Takt weiter",
            ));
            roll_pad(app, ui, &r, d, i, b);
        }
    }
}

/// Mode switches + 2×4 pad grid + one mode-specific row.
fn pads(app: &mut CrateDeckApp, ui: &mut egui::Ui, d: usize, ctl: &Ctl) {
    let sh = app.engine.shared.clone();
    let st = &sh.deck_status[d];
    let p = &sh.decks[d];
    let w = ui.available_width();
    let mode = app.decks[d].pad_mode;
    // Mode switches (segmented).
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let n = PadMode::ALL.len() as f32;
        let mw = (w - 3.0 * (n - 1.0)) / n;
        for m in PadMode::ALL {
            if widgets::dj_button(ui, m.label(), vec2(mw, 20.0), small(theme::TEXT, mode == m))
                .clicked()
            {
                app.decks[d].pad_mode = m;
            }
        }
    });
    let pad_w = ((w - 3.0 * 6.0) / 4.0).max(30.0);
    let pad_h = 34.0;
    let ready = st.stems_ready.get();
    let gains: [f32; 4] = std::array::from_fn(|i| p.stems[i].get());
    for row in 0..2 {
        ui.horizontal(|ui| {
            for col in 0..4 {
                let i = row * 4 + col;
                match mode {
                    PadMode::HotCues => {
                        let set = st.hot_cues[i].get() >= 0.0;
                        let r = pad(
                            ui,
                            vec2(pad_w, pad_h),
                            &format!("{}", i + 1),
                            app.hot_colors[d][i],
                            set,
                        )
                        .on_hover_text(tr(
                            "Klick: setzen/springen · Rechtsklick: löschen · mit SLIP: spielt solange gedrückt",
                        ));
                        let shift = ui.input(|inp| inp.modifiers.shift);
                        if r.secondary_clicked() {
                            app.engine.send(Command::DeleteHotCue { deck: d, index: i });
                        } else {
                            // Press jumps, release ends a slip hold.
                            match primary_momentary(ui, &r, &mut app.decks[d].pad_held[i]) {
                                Some(true) if shift => {
                                    app.engine.send(Command::DeleteHotCue { deck: d, index: i });
                                }
                                Some(true) => {
                                    app.engine.send(Command::HotCue { deck: d, index: i });
                                }
                                Some(false) => {
                                    app.engine.send(Command::HotCueUp { deck: d, index: i });
                                }
                                None => {}
                            }
                        }
                    }
                    PadMode::Loop if row == 1 => {
                        // Loop rolls: held = loop, released = back in time.
                        const ROLLS: [f64; 4] = [0.125, 0.25, 0.5, 1.0];
                        let shift = ui.input(|inp| inp.modifiers.shift);
                        let b = ROLLS[col];
                        let held = app.decks[d].pad_held[i];
                        let r = pad(
                            ui,
                            vec2(pad_w, pad_h),
                            &format!("ROLL {}", beats_label(b)),
                            theme::LOOP,
                            held,
                        )
                        .on_hover_text(tr(
                            "Loop-Roll: gedrückt halten, beim Loslassen läuft der Track im Takt weiter (Shift: halbe Länge)",
                        ));
                        roll_pad(app, ui, &r, d, i, if shift { b / 2.0 } else { b });
                    }
                    PadMode::Loop => {
                        const SIZES: [f64; 4] = [1.0, 2.0, 4.0, 8.0];
                        let b = SIZES[col];
                        let len = st.loop_out.get() - st.loop_in.get();
                        // Loop length in beats of the grid (variable grids too).
                        let beats_in_loop = app.decks[d].loaded.as_ref().map(|t| {
                            t.grid.beat_at(st.loop_out.get()) - t.grid.beat_at(st.loop_in.get())
                        });
                        let active = st.loop_active.get()
                            && len > 0.0
                            && beats_in_loop.is_some_and(|x| (x - b).abs() < 0.01);
                        if pad(ui, vec2(pad_w, pad_h), &beats_label(b), theme::LOOP, active)
                            .on_hover_text(tf!(
                                "Auto-Loop {} Beats (nochmal: beenden)",
                                "Auto loop {} beats (again: exit)",
                                beats_label(b)
                            ))
                            .clicked()
                        {
                            ctl.state.loop_beats[d].set(b);
                            app.engine.send(Command::AutoLoop { deck: d, beats: b });
                        }
                    }
                    PadMode::Stems => {
                        if i < 4 {
                            let on = ready && gains[i] > 0.5;
                            if pad(ui, vec2(pad_w, pad_h), tr(STEM_LONG[i]), stem_color(i), on)
                                .on_hover_text(tr("Stem stumm schalten / einschalten"))
                                .clicked()
                                && ready
                            {
                                app.ctl.toggle_stem(d, i);
                            }
                        } else {
                            let (label, preset): (&str, [f32; 4]) = match i {
                                4 => ("ACAPELLA", [1.0, 0.0, 0.0, 0.0]),
                                5 => ("INSTR.", [0.0, 1.0, 1.0, 1.0]),
                                6 => ("DRUMS", [0.0, 1.0, 0.0, 0.0]),
                                _ => ("ALLE", [1.0; 4]),
                            };
                            let active = ready && gains == preset && i != 7;
                            if pad(ui, vec2(pad_w, pad_h), label, theme::TEXT, active).clicked()
                                && ready
                            {
                                // Second press restores the volumes from before.
                                let target = if i == 7 {
                                    app.decks[d].stem_preset_undo = None;
                                    [1.0; 4]
                                } else if active {
                                    app.decks[d].stem_preset_undo.take().unwrap_or([1.0; 4])
                                } else {
                                    if app.decks[d].stem_preset_undo.is_none() {
                                        app.decks[d].stem_preset_undo = Some(gains);
                                    }
                                    preset
                                };
                                for (k, g) in target.iter().enumerate() {
                                    p.stems[k].set(*g);
                                }
                            }
                        }
                    }
                    PadMode::BeatJump => {
                        const JUMPS: [f64; 8] = [-16.0, -8.0, -4.0, -1.0, 1.0, 4.0, 8.0, 16.0];
                        let b = JUMPS[i];
                        let label = if b > 0.0 {
                            format!("+{}", b as i32)
                        } else {
                            format!("{}", b as i32)
                        };
                        if pad(
                            ui,
                            vec2(pad_w, pad_h),
                            &label,
                            theme::DECK_A.gamma_multiply(0.9),
                            false,
                        )
                        .on_hover_text(tf!("{} Beats springen", "Jump {} beats", b as i32))
                        .clicked()
                        {
                            app.engine.send(Command::BeatJump { deck: d, beats: b });
                        }
                    }
                    PadMode::Fx => fx_pad(app, ui, d, i, vec2(pad_w, pad_h)),
                    PadMode::Sampler => {
                        let slot = app.sampler.page.min(1) * 8 + i;
                        super::sampler_ui::sampler_pad(app, ui, slot, vec2(pad_w, pad_h));
                    }
                    PadMode::Key => {
                        // −3 −2 −1 RESET / +1 +2 +3 KEY SYNC; the pad of the
                        // current shift lights up.
                        let shift = app.ctl.key_shift(d);
                        let has_key = app.played_key(d).is_some();
                        let (label, val): (String, Option<i32>) = match i {
                            0..=2 => (format!("−{}", 3 - i), Some(i as i32 - 3)),
                            3 => ("RESET".into(), Some(0)),
                            4..=6 => (format!("+{}", i - 3), Some(i as i32 - 3)),
                            _ => ("KEY SYNC".into(), None),
                        };
                        let synced = app.ctl.state.key_synced[d].get() && shift != 0;
                        let (color, active) = match val {
                            Some(0) => (theme::TEXT, shift == 0),
                            Some(v) if v.abs() >= crate::key_shift::KEY_SHIFT_WARN => {
                                (theme::CUE, shift == v)
                            }
                            Some(v) => (theme::LOOP, shift == v),
                            None => (theme::DECK_A, synced),
                        };
                        let hint = match val {
                            None => tr("Tonart an das andere Deck anpassen (nochmal: zurück auf 0)"),
                            Some(0) => tr("Key Shift auf 0"),
                            Some(_) => tr("Tonart in Halbtönen verschieben"),
                        };
                        if pad(ui, vec2(pad_w, pad_h), &label, color, active)
                            .on_hover_text(hint)
                            .clicked()
                            && has_key
                        {
                            match val {
                                Some(v) => app.ctl.set_key_shift(d, v),
                                None => app.key_sync_status(d),
                            }
                        }
                    }
                    PadMode::Grid => {
                        // Shift = coarse steps (10 ms / 0.1 BPM).
                        let coarse = ui.input(|inp| inp.modifiers.shift);
                        let ms = if coarse { 10.0 } else { 1.0 };
                        let db = if coarse { 0.1 } else { 0.01 };
                        let has_track = app.decks[d].loaded.is_some();
                        let (label, hint, action): (String, &str, GridAction) = match i {
                            0 => (
                                "DOWNBEAT".into(),
                                tr("Downbeat hier: die Abspielposition wird zur 1 des Takts"),
                                GridAction::DownbeatHere,
                            ),
                            1 => (
                                "BEAT".into(),
                                tr("Beat hier: nächsten Beat auf die Abspielposition legen (Taktzählung bleibt)"),
                                GridAction::BeatHere,
                            ),
                            2 => (
                                format!("−{ms:.0} ms"),
                                tr("Grid früher (Shift: 10 ms)"),
                                GridAction::NudgeMs(-ms),
                            ),
                            3 => (
                                format!("+{ms:.0} ms"),
                                tr("Grid später (Shift: 10 ms)"),
                                GridAction::NudgeMs(ms),
                            ),
                            4 => (
                                format!("BPM −{db}"),
                                tr("BPM verringern, Beat an der Abspielposition bleibt (Shift: 0,1)"),
                                GridAction::BpmDelta(-db),
                            ),
                            5 => (
                                format!("BPM +{db}"),
                                tr("BPM erhöhen, Beat an der Abspielposition bleibt (Shift: 0,1)"),
                                GridAction::BpmDelta(db),
                            ),
                            6 => ("÷2".into(), tr("BPM halbieren"), GridAction::Halve),
                            _ => ("×2".into(), tr("BPM verdoppeln"), GridAction::Double),
                        };
                        let c = if i < 2 { theme::LOOP } else { theme::TEXT };
                        if pad(ui, vec2(pad_w, pad_h), &label, c, false)
                            .on_hover_text(hint)
                            .clicked()
                            && has_track
                        {
                            app.grid_action_status(d, action);
                        }
                    }
                }
            }
        });
    }
    // Mode-specific secondary row (same height in every mode).
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        match mode {
            PadMode::Loop => {
                let bw = (w - 12.0) / 5.0;
                for (label, a) in [
                    ("IN", DeckAction::LoopIn),
                    ("OUT", DeckAction::LoopOut),
                    ("RELOOP", DeckAction::Reloop),
                    ("½", DeckAction::LoopHalve),
                    ("2×", DeckAction::LoopDouble),
                ] {
                    if widgets::dj_button(ui, label, vec2(bw, 20.0), small(theme::LOOP, false))
                        .clicked()
                    {
                        ctl.perform(Action::Deck(d, a), true);
                    }
                }
            }
            PadMode::Sampler => super::sampler_ui::sampler_row(app, ui, w),
            PadMode::Fx => {
                ui.label(
                    RichText::new(tr("Brake/Spinback:"))
                        .size(11.0)
                        .color(theme::TEXT_DIM),
                );
                let cur = (app.cfg.brake_len, app.cfg.brake_in_beats);
                let mut sel = cur;
                egui::ComboBox::from_id_salt(("brake_len", d))
                    .width(84.0)
                    .selected_text(crate::config::brake_label(cur.0, cur.1))
                    .show_ui(ui, |ui| {
                        for c in crate::config::BRAKE_CHOICES {
                            ui.selectable_value(&mut sel, c, crate::config::brake_label(c.0, c.1));
                        }
                    });
                if sel != cur {
                    app.set_brake_len(sel.0, sel.1);
                }
                let slip = p.slip.get();
                let text = if let Some(sp) = Some(st.slip_position.get()).filter(|x| *x >= 0.0) {
                    tf!(
                        "Slip läuft: zurück bei {}",
                        "Slip running: back at {}",
                        widgets::format_time(sp)
                    )
                } else if slip {
                    tr("SLIP an: Scratch, Loop, Hot Cue halten, Reverse bleiben im Takt").to_string()
                } else {
                    tr("Censor und Roll springen immer im Takt zurück").to_string()
                };
                ui.label(RichText::new(text).size(11.0).color(if slip {
                    theme::CUE
                } else {
                    theme::TEXT_DIM
                }));
            }
            PadMode::Key => {
                let text = match app.played_key(d) {
                    Some(pk) => crate::key_shift::played_tooltip(&pk),
                    None => tr("Keine Tonart – Track noch nicht analysiert").to_string(),
                };
                let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
                ui.painter().text(
                    r.left_center(),
                    Align2::LEFT_CENTER,
                    text,
                    FontId::proportional(11.0),
                    theme::TEXT_DIM,
                );
            }
            PadMode::Grid => {
                let bw = (w - 15.0) / 6.0;
                let taps = app.decks[d].tap.count();
                let tap_label = match app.decks[d].tap.bpm() {
                    Some(b) => format!("TAP {b:.1}"),
                    None if taps > 0 => format!("TAP {taps}/4"),
                    None => "TAP".into(),
                };
                if widgets::dj_button(ui, &tap_label, vec2(bw, 20.0), small(theme::CUE, taps > 0))
                    .on_hover_text(tr("Im Takt tippen – ab 4 Taps wird das Tempo übernommen"))
                    .clicked()
                {
                    app.grid_action_status(d, GridAction::Tap);
                }
                let rr = widgets::dj_button(ui, "RESET", vec2(bw, 20.0), small(theme::TEXT, false))
                    .on_hover_text(tr("Zurück zum Ergebnis der automatischen Analyse"));
                // With a variable grid (or a variable analysis result) ask
                // what to reset to.
                let reset_popup = egui::Id::new(("grid_reset_popup", d));
                if rr.clicked() {
                    if app.grid_reset_needs_choice(d) {
                        ui.memory_mut(|m| m.toggle_popup(reset_popup));
                    } else {
                        app.grid_action_status(d, GridAction::Reset);
                    }
                }
                egui::popup_below_widget(
                    ui,
                    reset_popup,
                    &rr,
                    egui::PopupCloseBehavior::CloseOnClickOutside,
                    |ui| {
                        ui.set_min_width(230.0);
                        ui.label(RichText::new(tr("Raster zurücksetzen auf …")).strong());
                        if ui.button(tr("das Ergebnis der Analyse")).clicked() {
                            app.grid_action_status(d, GridAction::Reset);
                            ui.memory_mut(|m| m.close_popup());
                        }
                        if ui
                            .button(tr("ein konstantes Raster (Tempo der Analyse)"))
                            .clicked()
                        {
                            app.grid_action_status(d, GridAction::ResetConstant);
                            ui.memory_mut(|m| m.close_popup());
                        }
                    },
                );
                // Tempo markers (variable grid).
                let markers = app.decks[d]
                    .loaded
                    .as_ref()
                    .map(|l| l.grid.markers.len())
                    .unwrap_or(0);
                let mr = widgets::dj_button(
                    ui,
                    &if markers > 1 {
                        format!("MARKER {markers}")
                    } else {
                        "MARKER".to_string()
                    },
                    vec2(bw, 20.0),
                    small(theme::CUE, markers > 1),
                )
                .on_hover_text(tr(
                    "Tempo-Marker: setzen, löschen, springen – für Tracks mit Tempowechsel",
                ));
                let marker_popup = egui::Id::new(("grid_marker_popup", d));
                if mr.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(marker_popup));
                }
                egui::popup_below_widget(
                    ui,
                    marker_popup,
                    &mr,
                    egui::PopupCloseBehavior::CloseOnClickOutside,
                    |ui| {
                        ui.set_min_width(230.0);
                        for (label, action) in [
                            (tr("Marker hier setzen"), GridAction::AddMarker),
                            (tr("Marker löschen (nächster)"), GridAction::RemoveMarker),
                            (tr("◀ Vorheriger Marker"), GridAction::PrevMarker),
                            (tr("Nächster Marker ▶"), GridAction::NextMarker),
                            (tr("Raster vereinfachen (mittleres Tempo)"), GridAction::Simplify),
                        ] {
                            if ui.button(label).clicked() {
                                app.grid_action_status(d, action);
                            }
                        }
                        ui.label(
                            RichText::new(tr(
                                "Verschieben, BPM, ×2/÷2 und Tap wirken auf den Abschnitt an der Abspielposition.",
                            ))
                            .size(10.5)
                            .color(theme::TEXT_DIM),
                        );
                    },
                );
                let locked = app.grid_locked(d);
                let r = widgets::dj_button(
                    ui,
                    if locked { "    LOCKED" } else { "    LOCK" },
                    vec2(bw, 20.0),
                    small(theme::RED, locked),
                )
                .on_hover_text(tr(
                    "Grid sperren: Analyse und Import überschreiben es nicht",
                ));
                paint_lock(
                    ui.painter(),
                    r.rect.left_center() + vec2(14.0, 0.0),
                    if locked { theme::BG } else { theme::TEXT_DIM },
                    locked,
                );
                if r.clicked() {
                    app.grid_action_status(d, GridAction::Lock(None));
                }
                // Automix mix points at the play position (right-click: automatic).
                for (out, label) in [(false, "MIX IN"), (true, "MIX OUT")] {
                    let manual = app.decks[d]
                        .loaded
                        .as_ref()
                        .and_then(|l| app.library.get(l.id))
                        .is_some_and(|t| if out { t.mix_out_manual } else { t.mix_in_manual });
                    let r = widgets::dj_button(
                        ui,
                        label,
                        vec2(bw, 20.0),
                        small(super::automix_ui::AUTOMIX, manual),
                    )
                    .on_hover_text(if out {
                        tr("Mix-Out für Automix auf den nächsten Beat an der Abspielposition (Rechtsklick: wieder automatisch)")
                    } else {
                        tr("Mix-In für Automix auf den nächsten Beat an der Abspielposition (Rechtsklick: wieder automatisch)")
                    });
                    if r.clicked() {
                        if let Some(l) = app.decks[d].loaded.as_ref() {
                            let at = crate::automix::snap_to_beat(
                                app.engine.shared.deck_status[d].position.get(),
                                &l.grid,
                            );
                            app.set_mix_point(d, out, Some(at));
                        }
                    }
                    if r.secondary_clicked() {
                        app.set_mix_point(d, out, None);
                    }
                }
            }
            _ => {
                let hint = match mode {
                    PadMode::HotCues => tr("Leeres Pad setzt · Rechtsklick löscht"),
                    PadMode::Stems if !ready => tr("Stems werden nach dem Laden getrennt"),
                    PadMode::Stems => tr("Pads schalten Stems stumm"),
                    _ => tr("Springt im Beatgrid (Loop wandert mit)"),
                };
                let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
                ui.painter().text(
                    r.left_center(),
                    Align2::LEFT_CENTER,
                    hint,
                    FontId::proportional(11.0),
                    theme::TEXT_DIM,
                );
            }
        }
    });
}

/// Stems as four mini channels: level meter + mute, with a source badge.
fn stem_channels(app: &mut CrateDeckApp, ui: &mut egui::Ui, d: usize) {
    let sh = app.engine.shared.clone();
    let st = &sh.deck_status[d];
    let p = &sh.decks[d];
    let ready = st.stems_ready.get();
    let badge = stem_badge(
        app.decks[d].stem_source.as_deref(),
        app.decks[d].stem_progress,
    );
    let w = ui.available_width();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        // Source badge.
        let (txt, col) = badge.unwrap_or_else(|| {
            (
                if app.decks[d].loaded.is_some() {
                    tr("keine Stems").into()
                } else {
                    "Stems".into()
                },
                theme::TEXT_DIM,
            )
        });
        egui::Frame::new()
            .fill(col.gamma_multiply(0.15))
            .stroke(Stroke::new(1.0_f32, col.gamma_multiply(0.7)))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.set_min_width(110.0);
                ui.label(RichText::new(txt).size(11.0).color(col));
            });
        // Wide enough for volume bar *and* filter knob per stem? Otherwise a
        // VOL / FILTER switch shows one of them for all four stems.
        let knob_w = 24.0;
        let full_w = ((w - 140.0) / 4.0 - 6.0).max(40.0);
        let both = full_w >= 84.0;
        let mut avail = w - 140.0;
        if !both {
            let label = if app.decks[d].stem_view_filter {
                "FILTER"
            } else {
                "VOL"
            };
            if widgets::dj_button(ui, label, vec2(42.0, 22.0), small(theme::TEXT, false))
                .on_hover_text(tr("Umschalten: Lautstärke oder Filter der Stems"))
                .clicked()
            {
                app.decks[d].stem_view_filter = !app.decks[d].stem_view_filter;
            }
            avail -= 48.0;
        }
        let ch_w = (avail / 4.0 - 6.0).max(40.0);
        let show_vol = both || !app.decks[d].stem_view_filter;
        let show_filter = both || app.decks[d].stem_view_filter;
        for k in 0..4 {
            let vol = p.stems[k].get();
            let flt = p.stem_filter[k].get();
            let on = vol > 0.001;
            let c = stem_color(k);
            let name = tr(STEM_LONG[k]);
            // Background of the whole channel, painted once its size is known.
            let bg = ui.painter().add(egui::Shape::Noop);
            let start = ui.cursor().min;
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                // Mute button: remembers the volume.
                let (btn, mute) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                let mute = mute.on_hover_text(format!(
                    "{name}: {}",
                    if on {
                        tr("an (Klick: stumm)")
                    } else {
                        tr("stumm (Klick: an)")
                    }
                ));
                if mute.clicked() && ready {
                    app.ctl.toggle_stem(d, k);
                }
                let painter = ui.painter();
                painter.rect_filled(btn, 4.0, if on && ready { c } else { theme::BUTTON_HOVER });
                painter.text(
                    btn.center(),
                    Align2::CENTER_CENTER,
                    STEM_NAMES[k],
                    theme::semibold(12.0),
                    if on && ready {
                        theme::BG
                    } else {
                        c.gamma_multiply(0.7)
                    },
                );
                // Volume: the fill is the set value, the thin bar on top the level.
                if show_vol {
                    let bar_w =
                        (ch_w - 22.0 - 6.0 - if show_filter { knob_w } else { 3.0 }).max(16.0);
                    let (cell, r) =
                        ui.allocate_exact_size(vec2(bar_w, 22.0), Sense::click_and_drag());
                    let area = cell.shrink2(vec2(0.0, 4.0));
                    let mut v = vol;
                    if r.double_clicked() {
                        v = 1.0;
                    } else if r.dragged() || r.clicked() {
                        if let Some(pt) = r.interact_pointer_pos() {
                            v = ((pt.x - area.left()) / area.width()).clamp(0.0, 1.0);
                        }
                    }
                    let painter = ui.painter();
                    painter.rect_filled(area, 2.0, theme::METER_BG);
                    painter.rect_filled(
                        Rect::from_min_size(area.min, vec2(area.width() * vol, area.height())),
                        2.0,
                        c.gamma_multiply(if ready { 0.4 } else { 0.15 }),
                    );
                    let mx = area.left() + area.width() * vol;
                    painter.line_segment(
                        [pos2(mx, area.top()), pos2(mx, area.bottom())],
                        Stroke::new(1.5_f32, c),
                    );
                    let lvl = widgets::meter_fraction(app.decks[d].stem_meter[k]);
                    painter.rect_filled(
                        Rect::from_min_size(
                            pos2(area.left(), area.center().y - 1.5),
                            vec2(area.width() * lvl, 3.0),
                        ),
                        1.0,
                        if on { theme::TEXT } else { theme::TEXT_DIM },
                    );
                    let r = r.on_hover_text(tf!(
                        "{name}: {:.0} % – ziehen, Mausrad ±5 %, Doppelklick 100 %",
                        "{name}: {:.0} % – drag, mouse wheel ±5 %, double-click 100 %",
                        vol * 100.0
                    ));
                    if r.hovered() {
                        let scroll = ui.input(|i| i.raw_scroll_delta.y);
                        if scroll != 0.0 {
                            v = (v + 0.05 * scroll.signum()).clamp(0.0, 1.0);
                        }
                    }
                    if (v - vol).abs() > 1e-6 && ready {
                        p.stems[k].set((v * 100.0).round() / 100.0);
                    }
                }
                // Filter knob: centre = off, left low-pass, right high-pass.
                if show_filter {
                    if !show_vol {
                        ui.add_space(((ch_w - 22.0 - 3.0 - 22.0) * 0.5 - 3.0).max(0.0));
                    }
                    let mut kv = (flt + 1.0) * 0.5;
                    let resp = widgets::knob(
                        ui,
                        &mut kv,
                        0.5,
                        "",
                        true,
                        if flt.abs() > 0.02 { c } else { theme::TEXT_DIM },
                        16.0,
                    );
                    let label = if flt < -0.02 {
                        tf!("Tiefpass {:.0} %", "low-pass {:.0} %", -flt * 100.0)
                    } else if flt > 0.02 {
                        tf!("Hochpass {:.0} %", "high-pass {:.0} %", flt * 100.0)
                    } else {
                        tr("aus").to_string()
                    };
                    let resp = resp.on_hover_text(tf!(
                        "{name} Filter: {label} – Doppelklick: aus",
                        "{name} filter: {label} – double-click: off"
                    ));
                    if resp.changed() && ready {
                        let f = kv * 2.0 - 1.0;
                        p.stem_filter[k].set(if f.abs() < 0.02 { 0.0 } else { f });
                    }
                }
            });
            let end_x = (ui.cursor().min.x - 6.0).max(start.x + ch_w);
            ui.painter().set(
                bg,
                egui::Shape::rect_filled(
                    Rect::from_min_max(start, pos2(end_x, start.y + 22.0)),
                    4.0,
                    theme::BUTTON,
                ),
            );
        }
    });
}

fn pitch_column(app: &mut CrateDeckApp, ui: &mut egui::Ui, d: usize, w: f32, h: f32) {
    let sh = app.engine.shared.clone();
    let p = &sh.decks[d];
    let st = &sh.deck_status[d];
    let color = theme::deck_color(d);
    ui.allocate_ui_with_layout(vec2(w, h), Layout::top_down(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        // Timecode vinyl on/off for this deck.
        let vinyl = p.vinyl.get();
        let tc_on = app.engine.timecode_input().is_some();
        let q = p.vinyl_signal.get();
        let vinyl_btn =
            widgets::dj_button(ui, "VINYL", vec2(w - 4.0, 20.0), small(theme::LOOP, vinyl))
                .on_hover_text(if tc_on {
                    tf!(
                        "Timecode-Vinyl steuert dieses Deck (Signal {:.0} %)",
                        "Timecode vinyl controls this deck (signal {:.0} %)",
                        q * 100.0
                    )
                } else {
                    tr("Timecode-Vinyl: zuerst unter Einstellungen → Timecode einrichten")
                        .to_string()
                });
        if vinyl_btn.clicked() {
            if !vinyl && !tc_on {
                app.settings.open = true;
                app.settings.tab = 1;
            } else {
                p.vinyl.set(!vinyl);
                if vinyl {
                    app.engine.send(Command::Pause(d));
                } else {
                    app.engine.send(Command::SetSync { deck: d, on: false });
                }
            }
        }
        // Range selector.
        let range = p.pitch_range.get();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (r, label) in [(0.08f32, "8"), (0.16, "16"), (0.5, "50")] {
                let on = (range - r).abs() < 1e-4;
                if widgets::dj_button(ui, label, vec2((w - 6.0) / 3.0, 18.0), small(color, on))
                    .on_hover_text(tf!("Pitch-Bereich ±{label} %", "Pitch range ±{label} %"))
                    .clicked()
                {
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
        let fader_h = (h - 110.0).clamp(70.0, 260.0);
        // Fader: top = slower (−), bottom = faster (+), like a turntable.
        let mut v = 0.5 - p.pitch.get() * 0.5;
        let resp = widgets::vfader(ui, &mut v, 0.5, vec2(38.0, fader_h), color, true)
            .on_hover_text(tr("Tempo (Doppelklick = 0 %, Shift = fein)"));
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
                "◀◀",
                vec2((w - 4.0) / 2.0, 22.0),
                ButtonStyle {
                    color: theme::TEXT,
                    active: app.decks[d].bend_mouse[0],
                    text_size: 14.0,
                },
            )
            .on_hover_text(tr("Pitch Bend: gedrückt halten = vorübergehend langsamer"));
            if let Some(pr) = momentary(&down, &mut app.decks[d].bend_mouse[0]) {
                app.ctl.perform(Action::Deck(d, DeckAction::BendDown), pr);
            }
            let up = widgets::dj_button(
                ui,
                "▶▶",
                vec2((w - 4.0) / 2.0, 22.0),
                ButtonStyle {
                    color: theme::TEXT,
                    active: app.decks[d].bend_mouse[1],
                    text_size: 14.0,
                },
            )
            .on_hover_text(tr("Pitch Bend: gedrückt halten = vorübergehend schneller"));
            if let Some(pr) = momentary(&up, &mut app.decks[d].bend_mouse[1]) {
                app.ctl.perform(Action::Deck(d, DeckAction::BendUp), pr);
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
    fn stem_badges() {
        assert_eq!(
            stem_badge(Some("KI: HTDemucs, gespeichert"), None)
                .unwrap()
                .0,
            "KI · vorberechnet"
        );
        assert_eq!(
            stem_badge(Some("CrateDeck DSP, live"), None).unwrap().0,
            "DSP · live"
        );
        assert!(stem_badge(None, Some(0.5)).unwrap().0.contains("50 %"));
        assert!(stem_badge(None, None).is_none());
    }
}
