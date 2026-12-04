//! GPU-rendered waveforms: a scrolling, frequency-coloured detail view and an
//! overview with play position. Every column is one quad in a single mesh,
//! which egui hands to wgpu as one draw call.

use crate::i18n::tr;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Mesh, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
};

use analysis::WavePoint;
use core_audio::params::DeckStatus;
use core_audio::HOT_CUES;

use super::theme;
use super::wave_style::{chrome, column_segments, Bands, Deck, WaveformStyle};
use crate::workers::LoadedTrack;

/// Snapshot of what the waveform needs from the deck status.
pub struct WaveState {
    /// Play position (s).
    pub pos: f64,
    /// Cue point (s).
    pub cue: f64,
    /// Hot cues (s, negative = unset).
    pub hot: [f64; HOT_CUES],
    /// Loop in (s).
    pub loop_in: f64,
    /// Loop out (s).
    pub loop_out: f64,
    /// Loop active.
    pub loop_active: bool,
    /// Grid edit mode: grid drawn prominently, dragging moves the grid.
    pub grid_edit: bool,
    /// Automix mix-in and mix-out (s), shown as markers.
    pub mix: Option<(f64, f64)>,
}

/// What the user did on the detail waveform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WaveInput {
    /// Seek to seconds.
    Seek(f64),
    /// Move the beatgrid by seconds (grid mode); `done` on release.
    ShiftGrid { seconds: f64, done: bool },
    /// Set a mix point by hand (`out` = mix-out); `None` = automatic again.
    MixPoint { out: bool, at: Option<f64> },
}

impl WaveState {
    /// Read from the shared status.
    pub fn from_status(st: &DeckStatus) -> Self {
        Self {
            pos: st.position.get(),
            cue: st.cue_point.get(),
            hot: std::array::from_fn(|i| st.hot_cues[i].get()),
            loop_in: st.loop_in.get(),
            loop_out: st.loop_out.get(),
            loop_active: st.loop_active.get(),
            grid_edit: false,
            mix: None,
        }
    }
}

/// Drawing parameters shared by all columns of one strip.
struct ColumnStyle {
    style: WaveformStyle,
    deck: Deck,
    cy: f32,
    half: f32,
    gain: f32,
}

/// Peak band levels (0..1) of a waveform bucket, with display auto-gain.
fn bands_of(p: WavePoint, gain: f32) -> Bands {
    let n = |v: u8| ((v as f32 / 255.0) * gain).min(1.0);
    Bands {
        low: n(p.low),
        mid: n(p.mid),
        high: n(p.high),
    }
}

/// Add one column (up to three symmetric segments) to the mesh.
/// `dim` < 1 fades the column (played part of the overview).
fn paint_column(mesh: &mut Mesh, cs: &ColumnStyle, x: f32, w: f32, p: WavePoint, dim: f32) {
    let (segs, n) = column_segments(cs.style, cs.deck, bands_of(p, cs.gain));
    for s in &segs[..n] {
        let h = s.half_height * cs.half;
        if h < 0.5 {
            continue;
        }
        let mut c = s.color.to_color32();
        if dim < 1.0 {
            c = c.gamma_multiply(dim);
        }
        mesh.add_colored_rect(
            Rect::from_min_max(pos2(x, cs.cy - h), pos2(x + w, cs.cy + h)),
            c,
        );
    }
}

fn display_gain(max_peak: u8) -> f32 {
    if max_peak == 0 {
        1.0
    } else {
        (230.0 / max_peak as f32).clamp(1.0, 4.0)
    }
}

/// Draw the scrolling detail waveform. Returns a seek target (seconds) if
/// the user clicked or dragged, or a grid shift in grid mode.
#[allow(clippy::too_many_arguments)]
pub fn detail(
    ui: &mut Ui,
    rect: Rect,
    deck: usize,
    track: Option<&LoadedTrack>,
    st: &WaveState,
    seconds_visible: f32,
    hot_colors: &[Color32; HOT_CUES],
    loading: Option<&str>,
    style: WaveformStyle,
) -> Option<WaveInput> {
    let id = ui.id().with(("wave_detail", deck));
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let ch = chrome(style);
    painter.rect_filled(rect, 6.0, ch.bg.to_color32());
    let color = theme::deck_color(deck);
    // Deck badge.
    let badge = Rect::from_min_size(rect.left_top() + vec2(4.0, 4.0), vec2(18.0, 16.0));
    let Some(t) = track else {
        painter.rect_filled(badge, 2.0, color);
        painter.text(
            badge.center(),
            Align2::CENTER_CENTER,
            crate::shortcuts::deck_letter(deck),
            FontId::proportional(12.0),
            theme::BG,
        );
        let msg = loading
            .map(|l| tf!("Lade „{l}“ …", "Loading “{l}” …"))
            .unwrap_or_else(|| tr("Track aus der Bibliothek hierher ziehen").to_string());
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            msg,
            FontId::proportional(14.0),
            theme::TEXT_DIM,
        );
        return None;
    };
    let w = rect.width();
    let pps = (w / seconds_visible.max(1.0)) as f64;
    let cx = rect.left() + w * 0.5;
    let cy = rect.center().y;
    let half = rect.height() * 0.5 - 3.0;
    let pos = st.pos;
    let wave = &t.wave;
    let gain = display_gain(wave.max_peak);
    // Loop region (behind the waveform).
    if st.loop_in >= 0.0 && st.loop_out > st.loop_in {
        let x0 = cx + ((st.loop_in - pos) * pps) as f32;
        let x1 = cx + ((st.loop_out - pos) * pps) as f32;
        let r = Rect::from_min_max(
            pos2(x0.max(rect.left()), rect.top()),
            pos2(x1.min(rect.right()), rect.bottom()),
        );
        if r.width() > 0.0 {
            let c = if st.loop_active {
                theme::LOOP
            } else {
                theme::ACCENT_DIM
            };
            painter.rect_filled(r, 0.0, c.gamma_multiply(0.18));
        }
    }
    // Waveform columns. Each column is the PEAK of each band over a fixed
    // slice of *track* time (anchored to the track, not the screen), so the
    // shape is stable and transients stay sharp – no smoothing across
    // columns. The column raster slides by the fractional scroll offset
    // (float translation) instead of being rounded to whole pixels.
    let mut mesh = Mesh::default();
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let col_w = 1.0 / ppp; // one physical pixel
    let col_t = col_w as f64 / pps; // seconds per column
    let cxs = (cx * ppp).round() / ppp;
    let scroll = pos / col_t;
    let k_center = scroll.floor();
    let frac = (scroll - k_center) as f32;
    let cs = ColumnStyle {
        style,
        deck: Deck::from_index(deck),
        cy,
        half,
        gain,
    };
    let n_left = ((cxs - rect.left()) / col_w).ceil() as i64 + 1;
    let n_right = ((rect.right() - cxs) / col_w).ceil() as i64 + 1;
    for k in -n_left..=n_right {
        let t0 = (k_center + k as f64) * col_t;
        let t1 = t0 + col_t;
        if t1 <= 0.0 || t0 >= t.duration {
            continue;
        }
        let x = cxs + (k as f32 - frac) * col_w;
        if x + col_w < rect.left() || x > rect.right() {
            continue;
        }
        let i0 = (t0.max(0.0) * wave.points_per_sec) as usize;
        let i1 = ((t1 * wave.points_per_sec) as usize).max(i0 + 1);
        paint_column(&mut mesh, &cs, x, col_w, wave.range_max(i0, i1), 1.0);
    }
    painter.add(Shape::mesh(mesh));
    // Beat grid.
    if t.bpm > 0.0 {
        let beat = 60.0 / t.bpm;
        let t_left = pos - (cx - rect.left()) as f64 / pps;
        let t_right = pos + (rect.right() - cx) as f64 / pps;
        let k0 = ((t_left - t.grid_offset) / beat).floor() as i64;
        let k1 = ((t_right - t.grid_offset) / beat).ceil() as i64;
        if k1 - k0 < 400 {
            for k in k0..=k1 {
                let bt = t.grid_offset + k as f64 * beat;
                if bt < 0.0 || bt > t.duration {
                    continue;
                }
                // Float position: lines are anti-aliased, so they glide sub-pixel too.
                let x = cx + ((bt - pos) * pps) as f32;
                let bar = k.rem_euclid(4) == 0;
                if st.grid_edit {
                    // Grid mode: bars bold, beats clearly visible, numbers 1–4.
                    let (w, c) = if bar {
                        (2.0_f32, theme::LOOP)
                    } else {
                        (1.0, Color32::from_white_alpha(110))
                    };
                    painter.line_segment(
                        [pos2(x, rect.top()), pos2(x, rect.bottom())],
                        Stroke::new(w, c),
                    );
                    if beat * pps > 14.0 {
                        let n = k.rem_euclid(4) + 1;
                        painter.text(
                            pos2(x + 3.0, rect.bottom() - 3.0),
                            Align2::LEFT_BOTTOM,
                            n.to_string(),
                            FontId::monospace(if bar { 11.0 } else { 9.5 }),
                            if bar { theme::LOOP } else { theme::TEXT_DIM },
                        );
                    }
                    continue;
                }
                let c = if bar { ch.grid_bar } else { ch.grid_beat };
                painter.line_segment(
                    [pos2(x, rect.top()), pos2(x, rect.bottom())],
                    Stroke::new(1.0_f32, c.to_color32()),
                );
            }
        }
    }
    // Slightly darken what has already been played (left of the playhead).
    if let Some(dim) = ch.played_dim {
        painter.rect_filled(
            Rect::from_min_max(rect.left_top(), pos2(cx, rect.bottom())),
            0.0,
            dim.to_color32(),
        );
    }
    // Cue point.
    let cue_x = cx + ((st.cue - pos) * pps) as f32;
    if cue_x >= rect.left() && cue_x <= rect.right() {
        let s = 6.0;
        painter.add(Shape::convex_polygon(
            vec![
                pos2(cue_x - s, rect.top()),
                pos2(cue_x + s, rect.top()),
                pos2(cue_x, rect.top() + s),
            ],
            theme::CUE,
            Stroke::NONE,
        ));
        painter.add(Shape::convex_polygon(
            vec![
                pos2(cue_x - s, rect.bottom()),
                pos2(cue_x, rect.bottom() - s),
                pos2(cue_x + s, rect.bottom()),
            ],
            theme::CUE,
            Stroke::NONE,
        ));
    }
    // Hot cues.
    for (i, &h) in st.hot.iter().enumerate() {
        if h < 0.0 {
            continue;
        }
        let x = cx + ((h - pos) * pps) as f32;
        if x < rect.left() - 20.0 || x > rect.right() {
            continue;
        }
        let c = hot_colors[i];
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(1.5_f32, c),
        );
        let tag = Rect::from_min_size(pos2(x, rect.top()), vec2(14.0, 14.0));
        painter.rect_filled(tag, 2.0, c);
        painter.text(
            tag.center(),
            Align2::CENTER_CENTER,
            format!("{}", i + 1),
            FontId::proportional(10.0),
            theme::BG,
        );
    }
    // Automix mix points.
    if let Some((mi, mo)) = st.mix {
        for (at, label) in [(mi, "IN"), (mo, "OUT")] {
            let x = cx + ((at - pos) * pps) as f32;
            if x < rect.left() - 30.0 || x > rect.right() {
                continue;
            }
            let c = super::automix_ui::AUTOMIX;
            painter.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(1.5_f32, c),
            );
            let tag = Rect::from_min_size(pos2(x, rect.bottom() - 12.0), vec2(26.0, 12.0));
            painter.rect_filled(tag, 2.0, c);
            painter.text(
                tag.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(9.0),
                theme::BG,
            );
        }
    }
    // Playhead.
    painter.line_segment(
        [pos2(cx, rect.top()), pos2(cx, rect.bottom())],
        Stroke::new(ch.playhead_width, ch.playhead.to_color32()),
    );
    painter.rect_filled(badge, 2.0, color);
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        crate::shortcuts::deck_letter(deck),
        FontId::proportional(12.0),
        theme::BG,
    );
    painter.rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0_f32, ch.border.to_color32()),
        StrokeKind::Inside,
    );
    // Right-click: set the Automix mix points by hand.
    let at_key = id.with("mix_at");
    if resp.secondary_clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            let at = (pos + (p.x - cx) as f64 / pps).clamp(0.0, t.duration);
            ui.data_mut(|d| d.insert_temp(at_key, at));
        }
    }
    let mut mix_input = None;
    resp.context_menu(|ui| {
        let raw: f64 = ui.data(|d| d.get_temp(at_key)).unwrap_or(pos);
        let at = crate::automix::snap_to_beat(raw, t.bpm, t.grid_offset);
        ui.label(
            egui::RichText::new(format!("Automix · {}", super::widgets::format_time(at)))
                .size(11.0)
                .color(theme::TEXT_DIM),
        );
        for (out, set, auto) in [
            (
                false,
                tr("Mix-In hier setzen"),
                tr("Mix-In wieder automatisch"),
            ),
            (
                true,
                tr("Mix-Out hier setzen"),
                tr("Mix-Out wieder automatisch"),
            ),
        ] {
            if ui.button(set).clicked() {
                mix_input = Some(WaveInput::MixPoint { out, at: Some(at) });
                ui.close_menu();
            }
            if ui.button(auto).clicked() {
                mix_input = Some(WaveInput::MixPoint { out, at: None });
                ui.close_menu();
            }
        }
    });
    if mix_input.is_some() {
        return mix_input;
    }
    // Interaction.
    if st.grid_edit && t.bpm > 0.0 {
        // Grid mode: dragging moves the grid with the mouse (Shift = fine).
        let fine = ui.input(|i| i.modifiers.shift);
        let scale = if fine { 0.2 } else { 1.0 };
        if resp.drag_stopped() {
            return Some(WaveInput::ShiftGrid {
                seconds: 0.0,
                done: true,
            });
        }
        if resp.dragged() {
            let dx = resp.drag_delta().x as f64;
            if dx != 0.0 {
                return Some(WaveInput::ShiftGrid {
                    seconds: dx / pps * scale,
                    done: false,
                });
            }
        }
        return None;
    }
    if resp.dragged() {
        let dx = resp.drag_delta().x as f64;
        if dx != 0.0 {
            return Some(WaveInput::Seek((pos - dx / pps).clamp(0.0, t.duration)));
        }
    } else if resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            return Some(WaveInput::Seek(
                (pos + (p.x - cx) as f64 / pps).clamp(0.0, t.duration),
            ));
        }
    }
    None
}

/// Draw the overview waveform. Returns a seek target (seconds).
pub fn overview(
    ui: &mut Ui,
    height: f32,
    deck: usize,
    track: Option<&LoadedTrack>,
    st: &WaveState,
    hot_colors: &[Color32; HOT_CUES],
    style: WaveformStyle,
) -> Option<f64> {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let ch = chrome(style);
    painter.rect_filled(rect, 6.0, ch.bg.to_color32());
    let Some(t) = track else {
        painter.rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0_f32, ch.border.to_color32()),
            StrokeKind::Inside,
        );
        return None;
    };
    let n = t.overview.len().max(1);
    let w = rect.width();
    let cy = rect.center().y;
    let half = rect.height() * 0.5 - 2.0;
    let gain = display_gain(t.wave.max_peak);
    let frac = if t.duration > 0.0 {
        (st.pos / t.duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let play_x = rect.left() + w * frac as f32;
    // Loop region.
    if st.loop_in >= 0.0 && st.loop_out > st.loop_in && t.duration > 0.0 {
        let x0 = rect.left() + w * (st.loop_in / t.duration) as f32;
        let x1 = rect.left() + w * (st.loop_out / t.duration) as f32;
        painter.rect_filled(
            Rect::from_min_max(pos2(x0, rect.top()), pos2(x1.max(x0 + 2.0), rect.bottom())),
            0.0,
            theme::LOOP.gamma_multiply(if st.loop_active { 0.35 } else { 0.15 }),
        );
    }
    let mut mesh = Mesh::default();
    let cols = w.floor().max(1.0) as usize;
    let cs = ColumnStyle {
        style,
        deck: Deck::from_index(deck),
        cy,
        half,
        gain,
    };
    for c in 0..cols {
        let a = c * n / cols;
        let b = ((c + 1) * n / cols).max(a + 1).min(n);
        let mut p = WavePoint::default();
        for q in &t.overview[a..b] {
            p.peak = p.peak.max(q.peak);
            p.low = p.low.max(q.low);
            p.mid = p.mid.max(q.mid);
            p.high = p.high.max(q.high);
        }
        let x = rect.left() + c as f32;
        let dim = if x < play_x { 0.45 } else { 1.0 };
        paint_column(&mut mesh, &cs, x, 1.0, p, dim);
    }
    painter.add(Shape::mesh(mesh));
    if t.duration > 0.0 {
        let cx = rect.left() + w * (st.cue / t.duration) as f32;
        painter.line_segment(
            [pos2(cx, rect.top()), pos2(cx, rect.bottom())],
            Stroke::new(1.5_f32, theme::CUE),
        );
        if let Some((mi, mo)) = st.mix {
            for at in [mi, mo] {
                let x = rect.left() + w * (at / t.duration).clamp(0.0, 1.0) as f32;
                painter.line_segment(
                    [pos2(x, rect.bottom() - 10.0), pos2(x, rect.bottom())],
                    Stroke::new(3.0_f32, super::automix_ui::AUTOMIX),
                );
            }
        }
        for (i, &h) in st.hot.iter().enumerate() {
            if h >= 0.0 {
                let x = rect.left() + w * (h / t.duration) as f32;
                painter.line_segment(
                    [pos2(x, rect.top()), pos2(x, rect.top() + 8.0)],
                    Stroke::new(3.0_f32, hot_colors[i]),
                );
            }
        }
    }
    painter.line_segment(
        [pos2(play_x, rect.top()), pos2(play_x, rect.bottom())],
        Stroke::new(2.0_f32, Color32::WHITE),
    );
    painter.rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0_f32, ch.border.to_color32()),
        StrokeKind::Inside,
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() || resp.dragged() {
        if let Some(p) = resp.interact_pointer_pos() {
            let f = ((p.x - rect.left()) / w).clamp(0.0, 1.0) as f64;
            return Some(f * t.duration);
        }
    }
    None
}
