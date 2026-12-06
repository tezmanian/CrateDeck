//! Colours and global style: dark, high contrast, readable in dark clubs.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};

/// Window background.
pub const BG: Color32 = Color32::from_rgb(9, 10, 13);
/// Panel background.
pub const PANEL: Color32 = Color32::from_rgb(19, 21, 26);
/// Raised panel / header background.
pub const PANEL_HI: Color32 = Color32::from_rgb(27, 30, 37);
/// Borders.
pub const BORDER: Color32 = Color32::from_rgb(48, 53, 64);
/// Borders of form elements (checkbox, radio, slider rail, buttons).
pub const BORDER_HI: Color32 = Color32::from_rgb(78, 87, 106);
/// Border of a hovered form element.
pub const BORDER_HOVER: Color32 = Color32::from_rgb(120, 132, 156);
/// Fill of form elements (checkbox box, radio circle, slider rail) –
/// clearly lighter than the window.
pub const FORM: Color32 = Color32::from_rgb(52, 58, 72);
/// Fill of a hovered form element.
pub const FORM_HOVER: Color32 = Color32::from_rgb(66, 74, 92);
/// Window / settings background (darker than the form elements on it).
pub const WINDOW: Color32 = Color32::from_rgb(19, 21, 26);
/// Accent of switched-on form elements.
pub const ACCENT: Color32 = Color32::from_rgb(64, 170, 255);
/// Main text.
pub const TEXT: Color32 = Color32::from_rgb(236, 239, 244);
/// Secondary text.
pub const TEXT_DIM: Color32 = Color32::from_rgb(160, 168, 184);
/// Labels in the mixer (brighter than `TEXT_DIM`).
pub const LABEL: Color32 = Color32::from_rgb(175, 182, 196);
/// Deck A accent (blue).
pub const DECK_A: Color32 = Color32::from_rgb(64, 170, 255);
/// Deck B accent (orange).
pub const DECK_B: Color32 = Color32::from_rgb(255, 140, 50);
/// Deck C (lime green – apart from the melody stem's green and A's blue).
pub const DECK_C: Color32 = Color32::from_rgb(0xA3, 0xE6, 0x35);
/// Deck D (violet).
pub const DECK_D: Color32 = Color32::from_rgb(0xA0, 0x7C, 0xFF);
/// Play button.
pub const PLAY: Color32 = Color32::from_rgb(62, 222, 120);
/// Cue button.
pub const CUE: Color32 = Color32::from_rgb(255, 184, 0);
/// Loop accent.
pub const LOOP: Color32 = Color32::from_rgb(130, 225, 70);
/// Recording / warnings.
pub const RED: Color32 = Color32::from_rgb(255, 64, 64);
/// Neutral accent.
pub const ACCENT_DIM: Color32 = Color32::from_rgb(90, 98, 115);
/// Buttons.
pub const BUTTON: Color32 = Color32::from_rgb(30, 33, 41);
/// Hovered buttons.
pub const BUTTON_HOVER: Color32 = Color32::from_rgb(40, 44, 55);
/// Pressed buttons.
pub const BUTTON_PRESSED: Color32 = Color32::from_rgb(52, 57, 70);
/// Knob background ring.
pub const KNOB_BG: Color32 = Color32::from_rgb(14, 15, 19);
/// Knob cap.
pub const KNOB_CAP: Color32 = Color32::from_rgb(44, 48, 58);
/// Fader/knob track.
pub const TRACK: Color32 = Color32::from_rgb(60, 66, 82);
/// Fader cap.
pub const FADER_CAP: Color32 = Color32::from_rgb(70, 76, 90);
/// Scale ticks.
pub const TICK: Color32 = Color32::from_rgb(70, 76, 90);
/// Meter background.
pub const METER_BG: Color32 = Color32::from_rgb(3, 4, 5);
/// Meter green.
pub const METER_GREEN: Color32 = Color32::from_rgb(60, 220, 100);
/// Meter yellow.
pub const METER_YELLOW: Color32 = Color32::from_rgb(250, 210, 40);
/// Meter red.
pub const METER_RED: Color32 = Color32::from_rgb(255, 60, 50);
/// Waveform background.
pub const WAVE_BG: Color32 = Color32::from_rgb(5, 6, 8);

/// Accent colour of a deck.
pub fn deck_color(d: usize) -> Color32 {
    match d % 4 {
        0 => DECK_A,
        1 => DECK_B,
        2 => DECK_C,
        _ => DECK_D,
    }
}

/// Colour from 0xRRGGBB.
pub fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// Install the global style.
pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    let mut style = (*ctx.style()).clone();
    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = WINDOW;
    v.extreme_bg_color = BG;
    v.faint_bg_color = Color32::from_rgb(23, 25, 31);
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = Color32::from_rgb(40, 90, 150);
    v.selection.stroke = Stroke::new(1.0_f32, TEXT);
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    v.widgets.noninteractive.bg_fill = PANEL;
    // Checkbox boxes, radio circles and slider rails are drawn with `bg_fill`
    // and a stroke: both must stand out from the window (see the contrast test).
    v.widgets.inactive.bg_fill = FORM;
    v.widgets.inactive.weak_bg_fill = BUTTON;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_HI);
    v.widgets.hovered.bg_fill = FORM_HOVER;
    v.widgets.hovered.weak_bg_fill = BUTTON_HOVER;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_HOVER);
    v.widgets.active.bg_fill = BUTTON_PRESSED;
    v.widgets.active.bg_stroke = Stroke::new(1.5_f32, ACCENT);
    v.slider_trailing_fill = true;
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(4);
    }
    v.window_corner_radius = CornerRadius::same(6);
    style.text_styles = [
        (
            TextStyle::Heading,
            FontId::new(18.0, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
        (
            TextStyle::Monospace,
            FontId::new(13.0, FontFamily::Monospace),
        ),
        (
            TextStyle::Button,
            FontId::new(13.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(10.5, FontFamily::Proportional),
        ),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    style.spacing.button_padding = egui::vec2(8.0, 3.0);
    style.spacing.icon_width = 16.0;
    style.spacing.icon_width_inner = 9.0;
    style.spacing.icon_spacing = 7.0;
    style.spacing.slider_rail_height = 5.0;
    ctx.set_style(style);
}

/// Relative luminance of a colour (WCAG; used by the contrast tests).
#[cfg(test)]
pub fn luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let s = f32::from(v) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// Contrast ratio of two colours (1 = none, 21 = black on white).
#[cfg(test)]
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::*;

    /// Checkbox box, radio circle and slider rail of a switched-off element
    /// are drawn with `inactive.bg_fill` and `bg_stroke` on the window
    /// background: both must stand out clearly (they were practically
    /// invisible before).
    #[test]
    fn form_elements_stand_out_from_the_window() {
        let ctx = egui::Context::default();
        apply(&ctx);
        let v = ctx.style().visuals.clone();
        let win = v.window_fill;
        let fill = contrast(v.widgets.inactive.bg_fill, win);
        let stroke = contrast(v.widgets.inactive.bg_stroke.color, win);
        assert!(fill >= 1.5, "form fill on window: {fill:.2}:1");
        assert!(stroke >= 2.0, "form border on window: {stroke:.2}:1");
        assert!(v.widgets.inactive.bg_stroke.width >= 1.0);
        assert!(contrast(v.widgets.hovered.bg_stroke.color, win) > stroke);
        assert!(v.slider_trailing_fill, "the filled part of a rail shows");
        let s = ctx.style();
        assert!(s.spacing.slider_rail_height >= 4.0);
        assert!(s.spacing.icon_width >= 16.0);
    }

    #[test]
    fn text_and_labels_are_readable_on_the_panels() {
        for bg in [PANEL, WINDOW, PANEL_HI] {
            assert!(contrast(TEXT, bg) > 10.0);
            assert!(
                contrast(TEXT_DIM, bg) >= 6.0,
                "dim {:.1}",
                contrast(TEXT_DIM, bg)
            );
            assert!(
                contrast(LABEL, bg) >= 7.0,
                "labels {:.1}",
                contrast(LABEL, bg)
            );
        }
    }
}

/// Named font family for semibold UI text (titles, BPM).
pub const SEMIBOLD: &str = "semibold";

/// Semibold proportional font of a given size.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// Embed Inter (UI text) and JetBrains Mono (numbers, times). Both are
/// licensed under the SIL Open Font License (see `assets/fonts`). egui's
/// default fonts stay behind them as fallback for symbols and emoji.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let add = |fonts: &mut egui::FontDefinitions, name: &str, data: &'static [u8]| {
        fonts.font_data.insert(
            name.to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(data)),
        );
    };
    add(
        &mut fonts,
        "inter",
        include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    );
    add(
        &mut fonts,
        "inter-semibold",
        include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
    );
    add(
        &mut fonts,
        "jetbrains-mono",
        include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
    );
    let fallback_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(f) = fonts.families.get_mut(&FontFamily::Proportional) {
        f.insert(0, "inter".to_owned());
    }
    if let Some(f) = fonts.families.get_mut(&FontFamily::Monospace) {
        f.insert(0, "jetbrains-mono".to_owned());
    }
    let mut semi = vec!["inter-semibold".to_owned()];
    semi.extend(fallback_prop);
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), semi);
    ctx.set_fonts(fonts);
}
