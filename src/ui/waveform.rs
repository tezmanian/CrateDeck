//! GPU-rendered waveforms: a scrolling, frequency-coloured detail view and an
//! overview with play position. Every column is one quad in a single mesh,
//! which egui hands to wgpu as one draw call.

use crate::i18n::tr;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Mesh, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
};

use analysis::grid::BeatGrid;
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
    /// Playback rate of the deck (tempo incl. pitch, sync and bend): the
    /// waveform is drawn in real time, see [`TimeAxis`].
    pub rate: f64,
    /// Grid toggle (the GRID pad mode shows the grid anyway).
    pub show_grid: bool,
    /// Holding the mouse scratches (deck playing, mouse scratch on).
    pub scratch: bool,
    /// Slip: where the track would be without the scratch/loop/reverse (s).
    pub slip: Option<f64>,
    /// The shadow is the master during the sandbox (not slip).
    pub shadow_is_master: bool,
    /// Deck a Mix Point Link from this deck would start (menu entry).
    pub link_to: Option<usize>,
    /// Phrases (start, end, colour 0xRRGGBB) shown as bands in the overview.
    pub phrases: Vec<(f64, f64, u32)>,
    /// Regions with vocals (from the vocal stem) marked in the overview.
    pub vocals: Vec<(f64, f64)>,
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
    /// Mouse held on a playing deck: scratch; `delta` = platter movement in
    /// track seconds since the last frame.
    Scratch { delta: f64 },
    /// Link the mix-out of this deck with the mix-in of the other deck.
    Link,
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
            rate: 1.0,
            show_grid: true,
            scratch: false,
            slip: Some(st.slip_position.get()).filter(|p| *p >= 0.0),
            shadow_is_master: false,
            link_to: None,
            phrases: Vec::new(),
            vocals: Vec::new(),
        }
    }
}

/// Lowest playback rate used for drawing (scratching, braking, standstill).
pub const MIN_DISPLAY_RATE: f64 = 0.25;
/// Highest playback rate used for drawing.
pub const MAX_DISPLAY_RATE: f64 = 4.0;

/// Track time ↔ x of the scrolling waveforms, in **real time**: the zoom is
/// "real seconds per width", so a track second takes `1 / rate` of a real
/// second. Decks playing at the same tempo (SYNC) get equally wide beats,
/// scroll equally fast and their grids line up. The grid, every marker and
/// every mouse conversion go through this.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeAxis {
    /// x of the playhead.
    pub cx: f32,
    /// Play position (track seconds) at the playhead.
    pub pos: f64,
    /// Pixels per *track* second.
    pub pps: f64,
}

impl TimeAxis {
    /// Axis for a strip from `left` with `width`, showing `seconds_visible`
    /// real seconds, at play position `pos` and playback `rate`.
    pub fn new(left: f32, width: f32, seconds_visible: f32, pos: f64, rate: f64) -> Self {
        let rate = if rate.is_finite() {
            rate.abs().clamp(MIN_DISPLAY_RATE, MAX_DISPLAY_RATE)
        } else {
            1.0
        };
        Self {
            cx: left + width * 0.5,
            pos,
            pps: width as f64 / seconds_visible.max(1.0) as f64 / rate,
        }
    }

    /// x of track time `t`.
    pub fn x(&self, t: f64) -> f32 {
        self.cx + ((t - self.pos) * self.pps) as f32
    }

    /// Track time under `x`.
    pub fn t(&self, x: f32) -> f64 {
        self.pos + (x - self.cx) as f64 / self.pps
    }

    /// Track seconds of a horizontal distance.
    pub fn dt(&self, dx: f32) -> f64 {
        dx as f64 / self.pps
    }
}

/// Beat lines between `x0` and `x1`: (x, beat index; index % 4 == 0 is a bar).
pub fn grid_lines(
    axis: &TimeAxis,
    x0: f32,
    x1: f32,
    grid: &BeatGrid,
    duration: f64,
) -> Vec<(f32, i64)> {
    if grid.is_empty() {
        return Vec::new();
    }
    let (t0, t1) = (axis.t(x0).max(0.0), axis.t(x1).min(duration));
    if grid.beat_at(t1) - grid.beat_at(t0) > 400.0 {
        return Vec::new();
    }
    grid.beats_in(t0, t1).map(|(t, k)| (axis.x(t), k)).collect()
}

/// Is the grid drawn? The toggle decides, whatever the pad mode; the GRID
/// pad mode shows it anyway (for editing).
pub fn grid_visible(toggle_on: bool, grid_mode: bool) -> bool {
    toggle_on || grid_mode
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
    let axis = TimeAxis::new(rect.left(), w, seconds_visible, st.pos, st.rate);
    let pps = axis.pps;
    let cx = axis.cx;
    let cy = rect.center().y;
    let half = rect.height() * 0.5 - 3.0;
    let pos = st.pos;
    let wave = &t.wave;
    let gain = display_gain(wave.max_peak);
    // Loop region (behind the waveform).
    if st.loop_in >= 0.0 && st.loop_out > st.loop_in {
        let x0 = axis.x(st.loop_in);
        let x1 = axis.x(st.loop_out);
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
    // Beat grid: on/off with the grid toggle, always shown in grid mode.
    if !t.grid.is_empty() && grid_visible(st.show_grid, st.grid_edit) {
        let beat = t.grid.beat_len_at(pos);
        {
            let lines = grid_lines(&axis, rect.left(), rect.right(), &t.grid, t.duration);
            // Float positions: lines are anti-aliased, so they glide sub-pixel too.
            for (x, k) in lines {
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
                let (c, width) = if bar {
                    (ch.grid_bar, 1.5_f32)
                } else {
                    (ch.grid_beat, 1.0)
                };
                painter.line_segment(
                    [pos2(x, rect.top()), pos2(x, rect.bottom())],
                    Stroke::new(width, c.to_color32()),
                );
            }
            // Grid mode: the tempo markers as small flags with their tempo.
            if st.grid_edit && t.grid.is_variable() {
                for (i, m) in t.grid.markers.iter().enumerate() {
                    let x = axis.x(m.time);
                    if x < rect.left() - 60.0 || x > rect.right() {
                        continue;
                    }
                    let c = theme::CUE;
                    painter.line_segment(
                        [pos2(x, rect.top()), pos2(x, rect.bottom())],
                        Stroke::new(1.5_f32, c),
                    );
                    let bpm = t.grid.bpm_at(m.time + 1e-6);
                    let label = format!("{bpm:.1}");
                    let w = 6.0 + 6.0 * label.len() as f32;
                    let flag = Rect::from_min_size(pos2(x, rect.top() + 16.0), vec2(w, 13.0));
                    painter.rect_filled(flag, 2.0, c);
                    painter.text(
                        flag.center(),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::monospace(9.5),
                        theme::BG,
                    );
                    let _ = i;
                }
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
    let cue_x = axis.x(st.cue);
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
        let x = axis.x(h);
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
            let x = axis.x(at);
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
    // Slip shadow: a thin line where the track would be now (in the
    // sandbox: where the master is).
    if let Some(sp) = st.slip {
        let x = axis.x(sp);
        if x >= rect.left() && x <= rect.right() {
            let (label, col) = if st.shadow_is_master {
                ("MASTER", super::sandbox_ui::SANDBOX)
            } else {
                ("SLIP", theme::CUE)
            };
            painter.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(1.0_f32, col),
            );
            painter.text(
                pos2(x + 3.0, rect.top() + 2.0),
                Align2::LEFT_TOP,
                label,
                FontId::proportional(9.0),
                col,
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
            let at = axis.t(p.x).clamp(0.0, t.duration);
            ui.data_mut(|d| d.insert_temp(at_key, at));
        }
    }
    let mut mix_input = None;
    resp.context_menu(|ui| {
        let raw: f64 = ui.data(|d| d.get_temp(at_key)).unwrap_or(pos);
        let at = crate::automix::snap_to_beat(raw, &t.grid);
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
        if let Some(to) = st.link_to {
            ui.separator();
            if ui
                .button(tf!(
                    "Mix-Out mit dem Mix-In von Deck {} verknüpfen (Link)",
                    "Link the mix-out with the mix-in of deck {}",
                    crate::shortcuts::deck_letter(to)
                ))
                .clicked()
            {
                mix_input = Some(WaveInput::Link);
                ui.close_menu();
            }
        }
    });
    if mix_input.is_some() {
        return mix_input;
    }
    // Interaction.
    if st.grid_edit && !t.grid.is_empty() {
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
            let dx = resp.drag_delta().x;
            if dx != 0.0 {
                return Some(WaveInput::ShiftGrid {
                    seconds: axis.dt(dx) * scale,
                    done: false,
                });
            }
        }
        return None;
    }
    if st.scratch && resp.is_pointer_button_down_on() {
        // The record follows the mouse: dragging right pulls it back.
        let dx = if resp.dragged() {
            resp.drag_delta().x
        } else {
            0.0
        };
        return Some(WaveInput::Scratch {
            delta: -axis.dt(dx),
        });
    }
    if resp.dragged() {
        let dx = resp.drag_delta().x;
        if dx != 0.0 {
            return Some(WaveInput::Seek((pos - axis.dt(dx)).clamp(0.0, t.duration)));
        }
    } else if resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            return Some(WaveInput::Seek(axis.t(p.x).clamp(0.0, t.duration)));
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
    // Phrases: coloured bands along the bottom edge; vocals: a light
    // strip along the top edge.
    if t.duration > 0.0 {
        let x_of = |s: f64| rect.left() + w * (s / t.duration).clamp(0.0, 1.0) as f32;
        for (a, b, c) in &st.phrases {
            let col = Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, *c as u8);
            let (x0, x1) = (x_of(*a), x_of(*b));
            painter.rect_filled(
                Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom())),
                0.0,
                col.gamma_multiply(0.10),
            );
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(x0 + 0.5, rect.bottom() - 4.0),
                    pos2(x1 - 0.5, rect.bottom() - 1.0),
                ),
                1.0,
                col.gamma_multiply(0.85),
            );
        }
        for (a, b) in &st.vocals {
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(x_of(*a), rect.top() + 1.0),
                    pos2(x_of(*b), rect.top() + 3.0),
                ),
                1.0,
                Color32::from_rgb(0xF2, 0x8C, 0xD8).gamma_multiply(0.8),
            );
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Bar lines of a deck with `bpm` playing at `rate`, at the beat phase
    /// `phase` (0..1 of a bar) – as seen in a 1600 px strip showing 8 s.
    fn bars(bpm: f64, rate: f64, bar_phase: f64) -> Vec<f32> {
        let bar = 4.0 * 60.0 / bpm;
        let pos = 20.0 * bar + bar_phase * bar;
        let axis = TimeAxis::new(0.0, 1600.0, 8.0, pos, rate);
        grid_lines(&axis, 0.0, 1600.0, &BeatGrid::constant(bpm, 0.0), 600.0)
            .into_iter()
            .filter(|(_, k)| k.rem_euclid(4) == 0)
            .map(|(x, _)| x)
            .collect()
    }

    #[test]
    fn synced_decks_have_their_bar_lines_on_the_same_pixels() {
        // A: 96 BPM at 0 %. B: 86 BPM brought to 96 by SYNC (+11.63 %),
        // both at the same position inside the bar.
        for phase in [0.0, 0.3, 0.77] {
            let a = bars(96.0, 1.0, phase);
            let b = bars(86.0, 96.0 / 86.0, phase);
            assert_eq!(a.len(), b.len(), "same number of bars in view");
            assert!(a.len() >= 2);
            for (xa, xb) in a.iter().zip(&b) {
                assert!((xa - xb).abs() <= 1.0, "phase {phase}: {xa} vs {xb}");
            }
        }
        // Without real-time drawing they would drift apart (the bug).
        let wrong = TimeAxis::new(0.0, 1600.0, 8.0, 0.0, 1.0).pps * 4.0 * 60.0 / 86.0;
        let right = TimeAxis::new(0.0, 1600.0, 8.0, 0.0, 96.0 / 86.0).pps * 4.0 * 60.0 / 86.0;
        assert!((wrong / right - 96.0 / 86.0).abs() < 1e-9);
    }

    #[test]
    fn x_and_track_time_convert_both_ways() {
        for rate in [0.01, 0.25, 0.92, 1.0, 1.1163, 2.0, -1.0, f64::NAN] {
            let axis = TimeAxis::new(100.0, 1200.0, 8.0, 63.25, rate);
            for x in [100.0f32, 250.5, 700.0, 1299.0] {
                let t = axis.t(x);
                assert!((axis.x(t) - x).abs() < 1e-3, "rate {rate}: x {x}");
            }
            // Click to seek lands under the mouse pointer.
            assert!((axis.x(axis.t(333.0)) - 333.0).abs() < 1e-3);
            assert_eq!(axis.x(63.25), axis.cx);
            assert!((axis.dt(axis.x(64.25) - axis.cx) - 1.0).abs() < 1e-6);
        }
        // Very slow or stopped decks: the zoom is limited (no explosion).
        let slow = TimeAxis::new(0.0, 1600.0, 8.0, 0.0, 0.0);
        let normal = TimeAxis::new(0.0, 1600.0, 8.0, 0.0, 1.0);
        assert!((slow.pps / normal.pps - 1.0 / MIN_DISPLAY_RATE).abs() < 1e-9);
        // Backwards plays like forwards (no negative scale).
        assert_eq!(
            TimeAxis::new(0.0, 1600.0, 8.0, 0.0, -1.2).pps,
            TimeAxis::new(0.0, 1600.0, 8.0, 0.0, 1.2).pps
        );
        // The zoom is real seconds per width: 8 s of real time at any tempo.
        let fast = TimeAxis::new(0.0, 1600.0, 8.0, 0.0, 1.25);
        assert!(((fast.t(1600.0) - fast.t(0.0)) / 1.25 - 8.0).abs() < 1e-9);
    }

    #[test]
    fn grid_visibility_follows_the_toggle_in_every_pad_mode() {
        use crate::ui::deck::PadMode;
        for mode in PadMode::ALL {
            let grid_mode = mode == PadMode::Grid;
            assert!(grid_visible(true, grid_mode), "{mode:?}: on stays on");
            assert_eq!(grid_visible(false, grid_mode), grid_mode, "{mode:?}");
        }
    }
}
