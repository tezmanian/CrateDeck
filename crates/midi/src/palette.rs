//! Colour palette of a device: the values its pads understand and the
//! colour each one shows. A CrateDeck colour (hot cue) is sent as the value
//! of the nearest palette colour, measured in the CIE Lab space (close to
//! how different colours look). Lightness counts less than hue: an LED
//! shows its colour at full brightness, so light blue should become blue,
//! not white.

use serde::{Deserialize, Serialize};

/// One colour of the device: shown colour and the value to send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaletteColor {
    /// Shown colour, `"#rrggbb"`.
    pub rgb: String,
    /// MIDI value (velocity / CC value) for it.
    pub value: u8,
}

/// Parse `#rrggbb` (or `rrggbb`) into 0xRRGGBB.
pub fn parse_rgb(s: &str) -> Option<u32> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    u32::from_str_radix(h, 16).ok()
}

fn lab(rgb: u32) -> [f32; 3] {
    let lin = |c: u32| {
        let v = c as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(rgb >> 16 & 0xFF), lin(rgb >> 8 & 0xFF), lin(rgb & 0xFF));
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
    let f = |t: f32| {
        if t > 0.008856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// Below this chroma a colour counts as grey/white.
const GREY: f32 = 15.0;

/// How far palette colour `c` is from the wanted colour `w` (Lab): coloured
/// LEDs are compared by hue angle, greys by lightness; a grey never stands
/// in for a colour (and the other way round) unless nothing else exists.
fn dist(c: &[f32; 3], w: &[f32; 3]) -> f32 {
    let chroma = |x: &[f32; 3]| (x[1] * x[1] + x[2] * x[2]).sqrt();
    let plain = (c[0] - w[0]).powi(2) + (c[1] - w[1]).powi(2) + (c[2] - w[2]).powi(2);
    match (chroma(w) < GREY, chroma(c) < GREY) {
        (true, true) => (c[0] - w[0]).powi(2),
        (false, false) => {
            let h = |x: &[f32; 3]| x[2].atan2(x[1]).to_degrees();
            let mut d = (h(c) - h(w)).abs();
            if d > 180.0 {
                d = 360.0 - d;
            }
            d * d + 0.001 * plain
        }
        _ => 1.0e6 + plain,
    }
}

/// Value of the palette colour nearest to `rgb` (0xRRGGBB); `None` for an
/// empty palette.
pub fn nearest(palette: &[PaletteColor], rgb: u32) -> Option<u8> {
    let want = lab(rgb);
    palette
        .iter()
        .filter_map(|p| parse_rgb(&p.rgb).map(|c| (lab(c), p.value)))
        .map(|(c, v)| (dist(&c, &want), v))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| x.1)
}

/// Precomputed palette (Lab values), so the LED loop does no parsing.
#[derive(Debug, Clone, Default)]
pub struct Palette {
    entries: Vec<([f32; 3], u8)>,
}

impl Palette {
    /// From a mapping's colour list.
    pub fn new(colors: &[PaletteColor]) -> Self {
        Self {
            entries: colors
                .iter()
                .filter_map(|p| parse_rgb(&p.rgb).map(|c| (lab(c), p.value)))
                .collect(),
        }
    }

    /// No colours: the device has single-colour LEDs.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Value of the nearest colour.
    pub fn nearest(&self, rgb: u32) -> Option<u8> {
        let want = lab(rgb);
        self.entries
            .iter()
            .map(|(c, v)| (dist(c, &want), *v))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pal() -> Vec<PaletteColor> {
        [
            ("#ff0000", 0x60),
            ("#00ff00", 0x0C),
            ("#0000ff", 0x03),
            ("#ffff00", 0x6C),
            ("#ff00ff", 0x63),
            ("#ffffff", 0x7F),
        ]
        .iter()
        .map(|(c, v)| PaletteColor {
            rgb: c.to_string(),
            value: *v,
        })
        .collect()
    }

    #[test]
    fn nearest_colour_by_look() {
        let p = pal();
        assert_eq!(nearest(&p, 0xFF0000), Some(0x60));
        assert_eq!(nearest(&p, 0xE04848), Some(0x60), "light red is red");
        assert_eq!(nearest(&p, 0xFFB000), Some(0x6C), "amber is yellow");
        assert_eq!(nearest(&p, 0x3A8DDE), Some(0x03), "sky blue is blue");
        assert_eq!(nearest(&p, 0xC040FF), Some(0x63), "violet is magenta");
        assert_eq!(nearest(&p, 0xF0F0F0), Some(0x7F));
        assert_eq!(nearest(&[], 0xFF0000), None);
        let pre = Palette::new(&p);
        assert_eq!(pre.nearest(0x3A8DDE), Some(0x03));
        assert_eq!(parse_rgb("#12ab3C"), Some(0x12AB3C));
        assert_eq!(parse_rgb("red"), None);
    }
}
