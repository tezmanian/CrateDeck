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
/// Main text.
pub const TEXT: Color32 = Color32::from_rgb(236, 239, 244);
/// Secondary text.
pub const TEXT_DIM: Color32 = Color32::from_rgb(140, 148, 164);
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
pub const TRACK: Color32 = Color32::from_rgb(38, 42, 52);
/// Fader cap.
pub const FADER_CAP: Color32 = Color32::from_rgb(70, 76, 90);
/// Scale ticks.
pub const TICK: Color32 = Color32::from_rgb(70, 76, 90);
/// Meter background.
pub const METER_BG: Color32 = Color32::from_rgb(6, 7, 9);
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
    v.window_fill = PANEL_HI;
    v.extreme_bg_color = BG;
    v.faint_bg_color = Color32::from_rgb(23, 25, 31);
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = Color32::from_rgb(40, 90, 150);
    v.selection.stroke = Stroke::new(1.0_f32, TEXT);
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.inactive.bg_fill = BUTTON;
    v.widgets.inactive.weak_bg_fill = BUTTON;
    v.widgets.hovered.bg_fill = BUTTON_HOVER;
    v.widgets.hovered.weak_bg_fill = BUTTON_HOVER;
    v.widgets.active.bg_fill = BUTTON_PRESSED;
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
    ctx.set_style(style);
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
