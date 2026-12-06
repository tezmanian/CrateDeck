//! Custom controls: knobs, faders, meters and DJ-style buttons, drawn with
//! the egui painter for a high-contrast club look.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2,
};

use super::theme;

/// Rotary knob. `value` is normalised 0..1; `default` is restored on
/// double-click. Bipolar knobs draw their arc from the centre.
pub fn knob(
    ui: &mut Ui,
    value: &mut f32,
    default: f32,
    label: &str,
    bipolar: bool,
    color: Color32,
    diameter: f32,
) -> Response {
    let label_h = if label.is_empty() { 0.0 } else { 14.0 };
    let label_font = FontId::proportional(11.5);
    // The label may be wider than the knob: the cell grows with the text, so
    // nothing is cut off.
    let text_w = if label.is_empty() {
        0.0
    } else {
        ui.painter()
            .layout_no_wrap(label.to_string(), label_font.clone(), theme::LABEL)
            .size()
            .x
    };
    let size = vec2((diameter + 6.0).max(text_w + 4.0), diameter + label_h + 2.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    if resp.dragged() {
        let d = resp.drag_delta();
        let fine = ui.input(|i| i.modifiers.shift);
        let speed = if fine { 0.0015 } else { 0.006 };
        *value = (*value + (d.x - d.y) * speed).clamp(0.0, 1.0);
        resp.mark_changed();
    }
    if resp.double_clicked() {
        *value = default;
        resp.mark_changed();
    }
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            *value = (*value + scroll * 0.002).clamp(0.0, 1.0);
            resp.mark_changed();
        }
    }
    let p = ui.painter_at(rect.expand(3.0));
    let c = pos2(rect.center().x, rect.top() + diameter / 2.0 + 1.0);
    let r = diameter / 2.0;
    let start = std::f32::consts::PI * 0.75;
    let sweep = std::f32::consts::PI * 1.5;
    let arc = |from: f32, to: f32, radius: f32| -> Vec<Pos2> {
        let steps = 32;
        (0..=steps)
            .map(|i| {
                let a = from + (to - from) * i as f32 / steps as f32;
                c + vec2(a.cos(), a.sin()) * radius
            })
            .collect()
    };
    p.circle_filled(c, r, theme::KNOB_BG);
    p.add(Shape::line(
        arc(start, start + sweep, r - 2.0),
        Stroke::new(3.5_f32, theme::TRACK),
    ));
    // The centre position (EQ 0 dB, filter off) as a small tick.
    if bipolar {
        let a = start + sweep * 0.5;
        let d = vec2(a.cos(), a.sin());
        p.line_segment(
            [c + d * (r + 0.5), c + d * (r + 4.0)],
            Stroke::new(1.5_f32, theme::LABEL),
        );
    }
    let a_val = start + sweep * *value;
    let a_from = if bipolar { start + sweep * 0.5 } else { start };
    if (a_val - a_from).abs() > 0.01 {
        let (a, b) = if a_val > a_from {
            (a_from, a_val)
        } else {
            (a_val, a_from)
        };
        p.add(Shape::line(arc(a, b, r - 2.0), Stroke::new(4.0_f32, color)));
    }
    p.circle_filled(c, r - 6.0, theme::KNOB_CAP);
    let tip = c + vec2(a_val.cos(), a_val.sin()) * (r - 6.0);
    let base = c + vec2(a_val.cos(), a_val.sin()) * (r * 0.2);
    p.line_segment([base, tip], Stroke::new(2.5_f32, theme::TEXT));
    if !label.is_empty() {
        ui.painter().text(
            pos2(rect.center().x, rect.bottom() - 1.0),
            Align2::CENTER_BOTTOM,
            label,
            label_font,
            theme::LABEL,
        );
    }
    resp
}

/// Vertical fader, `value` 0 (bottom) … 1 (top).
pub fn vfader(
    ui: &mut Ui,
    value: &mut f32,
    default: f32,
    size: Vec2,
    color: Color32,
    center_mark: bool,
) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let cap_h = 28.0f32.min(size.y * 0.22);
    let travel = rect.height() - cap_h;
    if resp.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        let d = resp.drag_delta().y / travel * if fine { 0.2 } else { 1.0 };
        *value = (*value - d).clamp(0.0, 1.0);
        resp.mark_changed();
    } else if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let v = 1.0 - (pos.y - rect.top() - cap_h / 2.0) / travel;
            *value = v.clamp(0.0, 1.0);
            resp.mark_changed();
        }
    }
    if resp.double_clicked() {
        *value = default;
        resp.mark_changed();
    }
    let p = ui.painter_at(rect.expand(1.0));
    let track = Rect::from_center_size(rect.center(), vec2(8.0, rect.height() - cap_h * 0.5));
    p.rect_filled(track, 4.0, theme::TRACK);
    p.rect_stroke(
        track,
        4.0,
        Stroke::new(1.0_f32, theme::BORDER_HI),
        StrokeKind::Inside,
    );
    // Scale ticks.
    for i in 0..=10 {
        let y = rect.top() + cap_h / 2.0 + travel * i as f32 / 10.0;
        let w = if i % 5 == 0 { 9.0 } else { 5.0 };
        p.line_segment(
            [pos2(rect.left() + 2.0, y), pos2(rect.left() + 2.0 + w, y)],
            Stroke::new(1.0_f32, theme::TICK),
        );
        p.line_segment(
            [pos2(rect.right() - 2.0 - w, y), pos2(rect.right() - 2.0, y)],
            Stroke::new(1.0_f32, theme::TICK),
        );
    }
    if center_mark {
        let y = rect.top() + cap_h / 2.0 + travel * 0.5;
        p.line_segment(
            [pos2(rect.left(), y), pos2(rect.right(), y)],
            Stroke::new(1.5_f32, theme::ACCENT_DIM),
        );
    }
    let cy = rect.top() + cap_h / 2.0 + travel * (1.0 - *value);
    let cap = Rect::from_center_size(pos2(rect.center().x, cy), vec2(size.x - 4.0, cap_h));
    p.rect_filled(cap, 3.0, theme::FADER_CAP);
    p.rect_stroke(
        cap,
        3.0,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    p.line_segment(
        [pos2(cap.left() + 3.0, cy), pos2(cap.right() - 3.0, cy)],
        Stroke::new(2.0_f32, color),
    );
    resp
}

/// Horizontal fader (crossfader), `value` −1 … 1.
pub fn hfader(ui: &mut Ui, value: &mut f32, size: Vec2, color: Color32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let cap_w = 34.0;
    let travel = rect.width() - cap_w;
    if resp.dragged() {
        let d = resp.drag_delta().x / travel * 2.0;
        *value = (*value + d).clamp(-1.0, 1.0);
        resp.mark_changed();
    }
    if resp.double_clicked() {
        *value = 0.0;
        resp.mark_changed();
    }
    let p = ui.painter_at(rect.expand(1.0));
    let track = Rect::from_center_size(rect.center(), vec2(rect.width() - cap_w * 0.5, 8.0));
    p.rect_filled(track, 4.0, theme::TRACK);
    p.rect_stroke(
        track,
        4.0,
        Stroke::new(1.0_f32, theme::BORDER_HI),
        StrokeKind::Inside,
    );
    for i in 0..=8 {
        let x = rect.left() + cap_w / 2.0 + travel * i as f32 / 8.0;
        let h = if i % 4 == 0 { 7.0 } else { 4.0 };
        p.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.top() + h)],
            Stroke::new(1.0_f32, theme::TICK),
        );
        p.line_segment(
            [pos2(x, rect.bottom() - h), pos2(x, rect.bottom())],
            Stroke::new(1.0_f32, theme::TICK),
        );
    }
    let cx = rect.left() + cap_w / 2.0 + travel * (*value + 1.0) * 0.5;
    let cap = Rect::from_center_size(pos2(cx, rect.center().y), vec2(cap_w, rect.height() - 4.0));
    p.rect_filled(cap, 3.0, theme::FADER_CAP);
    p.rect_stroke(
        cap,
        3.0,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    p.line_segment(
        [pos2(cx, cap.top() + 3.0), pos2(cx, cap.bottom() - 3.0)],
        Stroke::new(2.0_f32, color),
    );
    resp
}

/// Linear level (0..~1.2) → meter fraction using a dB scale (−48 … +3 dB).
pub fn meter_fraction(level: f32) -> f32 {
    if level <= 1e-5 {
        return 0.0;
    }
    let db = 20.0 * level.log10();
    ((db + 48.0) / 51.0).clamp(0.0, 1.0)
}

/// Segmented vertical peak meter.
pub fn meter(ui: &Ui, rect: Rect, levels: &[f32]) {
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 2.0, theme::METER_BG);
    p.rect_stroke(
        rect,
        2.0,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    let n = levels.len().max(1);
    let gap = 2.0;
    let w = (rect.width() - gap * (n as f32 + 1.0)) / n as f32;
    let segs = 24;
    let seg_h = (rect.height() - 4.0) / segs as f32;
    for (k, &lvl) in levels.iter().enumerate() {
        let f = meter_fraction(lvl);
        let lit = (f * segs as f32).round() as usize;
        let x0 = rect.left() + gap + k as f32 * (w + gap);
        for s in 0..segs {
            let y1 = rect.bottom() - 2.0 - s as f32 * seg_h;
            let r = Rect::from_min_max(pos2(x0, y1 - seg_h + 1.0), pos2(x0 + w, y1));
            let frac = s as f32 / segs as f32;
            let on = s < lit;
            let col = if frac > 0.92 {
                theme::METER_RED
            } else if frac > 0.78 {
                theme::METER_YELLOW
            } else {
                theme::METER_GREEN
            };
            // Unlit segments are visible; the tip of the bar is brighter.
            let fill = if on && s + 1 == lit {
                col.lerp_to_gamma(Color32::WHITE, 0.35)
            } else if on {
                col
            } else {
                col.gamma_multiply(0.22)
            };
            p.rect_filled(r, 0.0, fill);
        }
    }
}

/// Style of a DJ button.
#[derive(Clone, Copy)]
pub struct ButtonStyle {
    /// Accent colour when active.
    pub color: Color32,
    /// Is it lit?
    pub active: bool,
    /// Text size.
    pub text_size: f32,
}

/// A rectangular DJ button with a lit state.
pub fn dj_button(ui: &mut Ui, text: &str, size: Vec2, style: ButtonStyle) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    paint_button(ui, rect, &resp, style);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(style.text_size),
        if style.active {
            theme::BG
        } else {
            style.color.gamma_multiply(0.95)
        },
    );
    resp
}

fn paint_button(ui: &Ui, rect: Rect, resp: &Response, style: ButtonStyle) {
    let p = ui.painter();
    let pressed = resp.is_pointer_button_down_on();
    let fill = if style.active {
        style.color
    } else if pressed {
        theme::BUTTON_PRESSED
    } else if resp.hovered() {
        theme::BUTTON_HOVER
    } else {
        theme::BUTTON
    };
    p.rect_filled(rect, CornerRadius::same(4), fill);
    let border = if style.active {
        style.color
    } else {
        style.color.gamma_multiply(0.55)
    };
    p.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.2_f32, border),
        StrokeKind::Inside,
    );
}

/// Transport icons drawn as vector shapes (independent of font coverage).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// ▶‖
    PlayPause,
    /// Cue.
    Cue,
}

/// Big transport button with a painted icon.
pub fn transport_button(
    ui: &mut Ui,
    icon: Icon,
    size: Vec2,
    style: ButtonStyle,
    playing: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    paint_button(ui, rect, &resp, style);
    let p = ui.painter();
    let fg = if style.active { theme::BG } else { style.color };
    let c = rect.center();
    let s = rect.height().min(rect.width()) * 0.22;
    match icon {
        Icon::PlayPause => {
            if playing {
                let w = s * 0.45;
                p.rect_filled(
                    Rect::from_center_size(c - vec2(s * 0.45, 0.0), vec2(w, s * 1.8)),
                    1.0,
                    fg,
                );
                p.rect_filled(
                    Rect::from_center_size(c + vec2(s * 0.45, 0.0), vec2(w, s * 1.8)),
                    1.0,
                    fg,
                );
            } else {
                let pts = vec![
                    c + vec2(-s * 0.7, -s),
                    c + vec2(s * 0.95, 0.0),
                    c + vec2(-s * 0.7, s),
                ];
                p.add(Shape::convex_polygon(pts, fg, Stroke::NONE));
            }
        }
        Icon::Cue => {
            p.text(
                c,
                Align2::CENTER_CENTER,
                "CUE",
                FontId::proportional(size.y * 0.3),
                fg,
            );
        }
    }
    resp
}

/// Small toggle pill.
pub fn toggle(ui: &mut Ui, text: &str, on: bool, color: Color32, width: f32) -> Response {
    dj_button(
        ui,
        text,
        vec2(width, 22.0),
        ButtonStyle {
            color,
            active: on,
            text_size: 11.5,
        },
    )
}

/// Section caption.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(10.5)
            .color(theme::TEXT_DIM)
            .strong(),
    );
}

/// Format seconds as m:ss.t
pub fn format_time(secs: f64) -> String {
    let s = secs.max(0.0);
    let m = (s / 60.0).floor();
    let r = s - m * 60.0;
    format!("{}:{:04.1}", m as u32, r)
}

/// Format seconds as m:ss
pub fn format_duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_formats() {
        assert_eq!(format_time(65.25), "1:05.2");
        assert_eq!(format_duration(359.6), "6:00");
        assert_eq!(format_duration(0.0), "0:00");
    }

    #[test]
    fn meter_scale() {
        assert_eq!(meter_fraction(0.0), 0.0);
        assert!((meter_fraction(1.0) - 48.0 / 51.0).abs() < 1e-4);
        assert!(meter_fraction(0.5) < meter_fraction(1.0));
    }
}
