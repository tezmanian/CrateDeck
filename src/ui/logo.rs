//! The CrateDeck mark, painted with the egui painter (sharp at any size, no
//! image dependency). Geometry follows `assets/branding/cratedeck-mark.svg`
//! on its 64×64 grid.

use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, Pos2, Rect, Shape, Stroke};

/// Deck A blue of the mark.
pub const MARK_A: Color32 = Color32::from_rgb(0x3B, 0x9E, 0xFF);
/// Deck B orange of the mark.
pub const MARK_B: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x3D);
/// Overlap ("lens") of the two platters.
pub const MARK_LENS: Color32 = Color32::from_rgb(0xF2, 0xF4, 0xF7);
/// Crossfader rail.
pub const MARK_RAIL: Color32 = Color32::from_rgb(0x4A, 0x52, 0x5E);
/// Crossfader knob.
pub const MARK_KNOB: Color32 = Color32::from_rgb(0xE6, 0xE8, 0xEB);
/// "Crate" in the word mark.
pub const WORD_CRATE: Color32 = Color32::from_rgb(0x5A, 0xAE, 0xFF);
/// "Deck" in the word mark.
pub const WORD_DECK: Color32 = MARK_B;

/// Below this height the crossfader is left out (like the small icon).
const FADER_MIN_HEIGHT: f32 = 30.0;

/// Size of the mark for a given height: with the crossfader the whole
/// 64×64 grid is used, without it only the circle area (48×32).
pub fn mark_size(height: f32) -> egui::Vec2 {
    if height >= FADER_MIN_HEIGHT {
        vec2(height, height)
    } else {
        vec2(height * 1.5, height)
    }
}

/// Paint the mark into `rect` (use [`mark_size`] for its size).
pub fn paint_mark(painter: &egui::Painter, rect: Rect) {
    let fader = rect.height() >= FADER_MIN_HEIGHT;
    // Visible part of the 64-grid: whole grid, or the circles' bounding box.
    let (gx, gy, gw, gh) = if fader {
        (0.0, 0.0, 64.0, 64.0)
    } else {
        (8.0, 12.0, 48.0, 32.0)
    };
    let s = (rect.width() / gw).min(rect.height() / gh);
    let origin = rect.center() - vec2(gw * s, gh * s) * 0.5;
    let p = |x: f32, y: f32| origin + vec2((x - gx) * s, (y - gy) * s);

    painter.circle_filled(p(24.0, 28.0), 16.0 * s, MARK_A);
    painter.circle_filled(p(40.0, 28.0), 16.0 * s, MARK_B);
    painter.add(Shape::convex_polygon(
        lens_points(p(24.0, 28.0), p(40.0, 28.0), 16.0 * s),
        MARK_LENS,
        Stroke::NONE,
    ));
    if fader {
        let rail = Rect::from_min_max(p(12.0, 53.0), p(52.0, 56.0));
        painter.rect_filled(rail, CornerRadius::same((1.5 * s) as u8), MARK_RAIL);
        let knob = Rect::from_min_max(p(28.0, 49.0), p(36.0, 60.0));
        painter.rect_filled(knob, CornerRadius::same((2.0 * s).round() as u8), MARK_KNOB);
    }
}

/// Outline of the intersection of two equal circles (centres on one
/// horizontal line): the arc of circle B's left side, then circle A's right
/// side. For the 64-grid the corners land at (32, 14.14) and (32, 41.86).
fn lens_points(a: Pos2, b: Pos2, r: f32) -> Vec<Pos2> {
    let half = (b.x - a.x) * 0.5;
    let theta = (half / r).clamp(-1.0, 1.0).acos(); // half-angle of each arc
    let n = 24;
    let mut pts = Vec::with_capacity(2 * n + 2);
    // Right arc belongs to circle A (centre left), angles −θ..θ.
    for i in 0..=n {
        let t = -theta + 2.0 * theta * i as f32 / n as f32;
        pts.push(pos2(a.x + r * t.cos(), a.y + r * t.sin()));
    }
    // Left arc belongs to circle B, angles π−θ..π+θ (continuing clockwise).
    for i in 0..=n {
        let t = std::f32::consts::PI - theta + 2.0 * theta * i as f32 / n as f32;
        pts.push(pos2(b.x + r * t.cos(), b.y + r * t.sin()));
    }
    pts
}

/// Mark plus the two-coloured word "CrateDeck" (bold).
pub fn logo(ui: &mut egui::Ui, height: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(mark_size(height), egui::Sense::hover());
    paint_mark(ui.painter(), rect);
    ui.add_space(2.0);
    let font = super::theme::semibold(height * 0.8);
    let mut job = egui::text::LayoutJob::default();
    let fmt = |c| egui::TextFormat::simple(font.clone(), c);
    job.append("Crate", 0.0, fmt(WORD_CRATE));
    job.append("Deck", 0.0, fmt(WORD_DECK));
    ui.label(job);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lens_corners_match_the_svg() {
        let pts = lens_points(pos2(24.0, 28.0), pos2(40.0, 28.0), 16.0);
        let top = pts.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        let bottom = pts.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!((top - 14.14).abs() < 0.02, "{top}");
        assert!((bottom - 41.86).abs() < 0.02, "{bottom}");
        assert!(pts.iter().all(|p| (p.x - 32.0).abs() <= 8.0 + 1e-3));
    }

    #[test]
    fn small_mark_drops_the_fader() {
        assert_eq!(mark_size(22.0), vec2(33.0, 22.0));
        assert_eq!(mark_size(64.0), vec2(64.0, 64.0));
    }
}
