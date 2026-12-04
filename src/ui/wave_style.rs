//! Waveform-Stile für CrateDeck.
//!
//! Drei umschaltbare Stile + Ist-Zustand ("Classic"), alle auf denselben
//! 3-Band-Daten (low / mid / high, je 0.0..=1.0 pro Pixelspalte).
//!
//! Wichtig fürs DJing: KEINE Glättung über Spalten. Pro Bildschirmspalte wird
//! das Maximum (Peak) jedes Bands über die Samples dieser Spalte genommen,
//! damit Kicks/Snares als scharfe Transienten sichtbar bleiben.
//!
//! Der Kern ist Framework-unabhängig (`column_segments`, `chrome`); das
//! Zeichnen mit egui übernimmt `ui::waveform` (ein Mesh pro Streifen,
//! Spalten auf festem Zeitraster, gleitend sub-pixel verschoben).

use crate::i18n::tr;
use serde::{Deserialize, Serialize};

/// RGBA-Farbe, 0..=255.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    /// Opake Farbe.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Rgba(r, g, b, 255)
    }
    /// Gleiche Farbe mit neuem Alpha (0..=255).
    pub const fn with_alpha(self, a: u8) -> Self {
        Rgba(self.0, self.1, self.2, a)
    }
    /// Lineare Mischung.
    pub fn lerp(self, other: Rgba, t: f32) -> Rgba {
        let t = t.clamp(0.0, 1.0);
        let l = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgba(
            l(self.0, other.0),
            l(self.1, other.1),
            l(self.2, other.2),
            l(self.3, other.3),
        )
    }
    /// Als egui-Farbe.
    pub fn to_color32(self) -> eframe::egui::Color32 {
        eframe::egui::Color32::from_rgba_unmultiplied(self.0, self.1, self.2, self.3)
    }
}

/// Welche Darstellung der Nutzer gewählt hat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WaveformStyle {
    /// Bisherige Darstellung (gesättigt, reines Schwarz).
    Classic,
    /// Variante 1: 3-Band gedämpft (Bass blau, Mitten amber, Höhen hell).
    #[default]
    ThreeBandMuted,
    /// Variante 2: eine Form, Farbe pro Spalte nach Klangcharakter.
    Spectral,
    /// Variante 3: Deck-Farbe, volle Auflösung.
    DeckColor,
}

impl WaveformStyle {
    /// Alle Stile in Anzeige-Reihenfolge.
    pub const ALL: [WaveformStyle; 4] = [
        WaveformStyle::Classic,
        WaveformStyle::ThreeBandMuted,
        WaveformStyle::Spectral,
        WaveformStyle::DeckColor,
    ];

    /// Anzeigename.
    pub fn label(self) -> &'static str {
        match self {
            WaveformStyle::Classic => tr("Klassisch"),
            WaveformStyle::ThreeBandMuted => tr("3-Band (gedämpft)"),
            WaveformStyle::Spectral => tr("Spektral"),
            WaveformStyle::DeckColor => tr("Deck-Farbe"),
        }
    }
}

/// Welches Deck – bestimmt die Akzentfarbe in `DeckColor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deck {
    /// Deck A (blau).
    A,
    /// Deck B (orange).
    B,
}

impl Deck {
    /// Aus dem Deck-Index.
    pub fn from_index(d: usize) -> Self {
        if d.is_multiple_of(2) {
            Deck::A
        } else {
            Deck::B
        }
    }
}

/// Feste Paletten (identisch zu den Mockups).
#[allow(missing_docs)]
pub mod palette {
    use super::Rgba;

    // Gemeinsam für die neuen Stile
    pub const BG: Rgba = Rgba::rgb(0x12, 0x15, 0x19);
    pub const BORDER: Rgba = Rgba::rgb(0x23, 0x28, 0x31);
    pub const GRID_BEAT: Rgba = Rgba(255, 255, 255, 58); // ~23 %
    pub const GRID_BAR: Rgba = Rgba(255, 255, 255, 128); // ~50 %
    pub const PLAYHEAD: Rgba = Rgba::rgb(0xFF, 0x3B, 0x4E);
    /// Overlay über bereits gespieltem Bereich (links vom Playhead).
    pub const PLAYED_DIM: Rgba = Rgba(0x12, 0x15, 0x19, 56); // ~22 %

    // Classic (Ist-Zustand)
    pub const CLASSIC_BG: Rgba = Rgba::rgb(0, 0, 0);
    pub const CLASSIC_OUTER: Rgba = Rgba::rgb(0xFF, 0x9A, 0x1F);
    pub const CLASSIC_MID: Rgba = Rgba::rgb(0x2F, 0x7B, 0xFF);
    pub const CLASSIC_CORE: Rgba = Rgba::rgb(0xFF, 0xFF, 0xFF);
    pub const CLASSIC_GRID_BEAT: Rgba = Rgba(255, 255, 255, 115);
    pub const CLASSIC_GRID_BAR: Rgba = Rgba(255, 255, 255, 180);
    pub const CLASSIC_PLAYHEAD: Rgba = Rgba::rgb(0xFF, 0x2D, 0x55);

    // Variante 1: 3-Band gedämpft
    pub const BAND_LOW: Rgba = Rgba::rgb(0x3E, 0x78, 0xD0);
    pub const BAND_MID: Rgba = Rgba::rgb(0xD4, 0x92, 0x4A);
    pub const BAND_HIGH: Rgba = Rgba::rgb(0xE2, 0xE5, 0xEA);

    // Variante 2: Spektralverlauf (Bass -> Mitten -> Höhen)
    pub const SPEC_LOW: Rgba = Rgba::rgb(0x3A, 0x66, 0xC8);
    pub const SPEC_MID: Rgba = Rgba::rgb(0xD6, 0x8A, 0x3A);
    pub const SPEC_HIGH: Rgba = Rgba::rgb(0xEA, 0xE4, 0xD8);

    // Variante 3: Deck-Farben
    pub const DECK_A: Rgba = Rgba::rgb(0x4C, 0x8D, 0xF6);
    pub const DECK_A_CORE: Rgba = Rgba(0xC8, 0xDC, 0xFC, 230);
    pub const DECK_B: Rgba = Rgba::rgb(0xF0, 0x96, 0x3C);
    pub const DECK_B_CORE: Rgba = Rgba(0xFC, 0xE0, 0xC4, 230);
}

/// Band-Pegel einer Bildschirmspalte (Peak pro Band, 0.0..=1.0).
#[derive(Clone, Copy, Debug, Default)]
pub struct Bands {
    /// Bass.
    pub low: f32,
    /// Mitten.
    pub mid: f32,
    /// Höhen.
    pub high: f32,
}

impl Bands {
    /// Gesamthüllkurve aus den Bändern (Gewichtung wie im Mockup).
    pub fn total(&self) -> f32 {
        (self.low * 0.72 + self.mid * 0.5 + self.high * 0.38).min(1.0)
    }

    /// 0.0 = bassdominiert, 1.0 = höhendominiert.
    pub fn brightness(&self) -> f32 {
        let num = self.mid * 0.6 + self.high;
        let den = self.low + self.mid * 0.6 + self.high + 1e-3;
        (num / den).clamp(0.0, 1.0)
    }
}

/// Ein senkrechtes, zur Mittellinie symmetrisches Segment.
/// `half_height` ist relativ (0.0..=1.0 der halben Streifenhöhe).
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    /// Relative halbe Höhe.
    pub half_height: f32,
    /// Farbe.
    pub color: Rgba,
}

/// Liefert die Segmente einer Spalte, von hinten nach vorne zu zeichnen.
/// Maximal 3 Segmente, keine Allokation.
pub fn column_segments(style: WaveformStyle, deck: Deck, b: Bands) -> ([Segment; 3], usize) {
    use palette::*;
    let empty = Segment {
        half_height: 0.0,
        color: BG,
    };
    let seg = |h: f32, c: Rgba| Segment {
        half_height: h.clamp(0.0, 1.0),
        color: c,
    };

    match style {
        WaveformStyle::Classic => (
            [
                seg(b.total() * 1.04, CLASSIC_OUTER),
                seg((b.low * 0.5 + b.mid * 0.4) * 0.92, CLASSIC_MID),
                seg(b.high * 0.36, CLASSIC_CORE),
            ],
            3,
        ),
        WaveformStyle::ThreeBandMuted => (
            [
                seg(b.low * 0.92, BAND_LOW),
                seg(b.mid * 0.68, BAND_MID),
                seg(b.high * 0.44, BAND_HIGH),
            ],
            3,
        ),
        WaveformStyle::Spectral => {
            // 7 Stufen wie im Mockup.
            const STEPS: f32 = 7.0;
            let t = ((b.brightness() * STEPS * 1.1).floor().min(STEPS - 1.0)) / (STEPS - 1.0);
            let c = if t < 0.5 {
                SPEC_LOW.lerp(SPEC_MID, t * 2.0)
            } else {
                SPEC_MID.lerp(SPEC_HIGH, (t - 0.5) * 2.0)
            };
            ([seg(b.total() * 1.04, c), empty, empty], 1)
        }
        WaveformStyle::DeckColor => {
            let (base, core) = match deck {
                Deck::A => (DECK_A, DECK_A_CORE),
                Deck::B => (DECK_B, DECK_B_CORE),
            };
            (
                [
                    seg(b.total() * 1.04, base.with_alpha(97)), // ~38 %
                    seg((b.low * 0.8 + b.mid * 0.25) * 0.92, base.with_alpha(242)),
                    seg(b.high * 0.4, core),
                ],
                3,
            )
        }
    }
}

/// Hintergrund-, Grid- und Playhead-Farben je Stil.
pub struct Chrome {
    /// Hintergrund.
    pub bg: Rgba,
    /// Rahmen.
    pub border: Rgba,
    /// Beat-Linie.
    pub grid_beat: Rgba,
    /// Takt-Linie.
    pub grid_bar: Rgba,
    /// Playhead.
    pub playhead: Rgba,
    /// Playhead-Breite.
    pub playhead_width: f32,
    /// Abdunklung des gespielten Bereichs.
    pub played_dim: Option<Rgba>,
}

/// Chrome eines Stils.
pub fn chrome(style: WaveformStyle) -> Chrome {
    use palette::*;
    match style {
        WaveformStyle::Classic => Chrome {
            bg: CLASSIC_BG,
            border: BORDER,
            grid_beat: CLASSIC_GRID_BEAT,
            grid_bar: CLASSIC_GRID_BAR,
            playhead: CLASSIC_PLAYHEAD,
            playhead_width: 3.0,
            played_dim: None,
        },
        _ => Chrome {
            bg: BG,
            border: BORDER,
            grid_beat: GRID_BEAT,
            grid_bar: GRID_BAR,
            playhead: PLAYHEAD,
            playhead_width: 2.0,
            played_dim: Some(PLAYED_DIM),
        },
    }
}

/// Peak pro Band über einen Bereich (für eine Bildschirmspalte).
/// (Die App nutzt dafür `WaveformData::range_max` auf denselben Daten.)
/// Nimmt das MAXIMUM, nicht den Mittelwert – sonst verschwinden die Transienten.
#[cfg_attr(not(test), allow(dead_code))]
pub fn peak_over(analysis: &[Bands], from: usize, to: usize) -> Bands {
    let to = to.min(analysis.len());
    let mut out = Bands::default();
    for b in analysis.get(from..to).unwrap_or(&[]) {
        out.low = out.low.max(b.low);
        out.mid = out.mid.max(b.mid);
        out.high = out.high.max(b.high);
    }
    out
}

/// Auswahl für Ansicht/Einstellungen. Gibt `true` zurück, wenn geändert.
pub fn style_picker(ui: &mut eframe::egui::Ui, style: &mut WaveformStyle) -> bool {
    let before = *style;
    eframe::egui::ComboBox::from_label(tr("Waveform-Stil"))
        .selected_text(style.label())
        .show_ui(ui, |ui| {
            for s in WaveformStyle::ALL {
                ui.selectable_value(style, s, s.label());
            }
        });
    before != *style
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_beatgrid_is_clearly_visible_in_every_style() {
        for s in WaveformStyle::ALL {
            let c = chrome(s);
            // Bars at least ~45 %, beats at least ~20 % opacity.
            assert!(c.grid_bar.3 >= 115, "{s:?}: bar alpha {}", c.grid_bar.3);
            assert!(c.grid_beat.3 >= 51, "{s:?}: beat alpha {}", c.grid_beat.3);
            assert!(c.grid_bar.3 > c.grid_beat.3, "{s:?}: bars stand out");
            // Light lines on a dark background.
            let lum = |r: Rgba| r.0 as u32 + r.1 as u32 + r.2 as u32;
            assert!(lum(c.grid_bar) > lum(c.bg) + 300, "{s:?}: contrast");
        }
    }

    #[test]
    fn peak_keeps_transient() {
        let mut a = vec![
            Bands {
                low: 0.1,
                mid: 0.1,
                high: 0.1
            };
            64
        ];
        a[30].low = 0.95;
        assert!((peak_over(&a, 0, 64).low - 0.95).abs() < 1e-6);
    }

    #[test]
    fn segments_in_range() {
        let b = Bands {
            low: 1.0,
            mid: 1.0,
            high: 1.0,
        };
        for s in WaveformStyle::ALL {
            for d in [Deck::A, Deck::B] {
                let (segs, n) = column_segments(s, d, b);
                assert!((1..=3).contains(&n));
                assert!(segs[..n]
                    .iter()
                    .all(|x| (0.0..=1.0).contains(&x.half_height)));
            }
        }
    }

    #[test]
    fn spectral_colour_follows_brightness() {
        let bass = Bands {
            low: 1.0,
            mid: 0.0,
            high: 0.0,
        };
        let hats = Bands {
            low: 0.0,
            mid: 0.0,
            high: 1.0,
        };
        let (a, _) = column_segments(WaveformStyle::Spectral, Deck::A, bass);
        let (b, _) = column_segments(WaveformStyle::Spectral, Deck::A, hats);
        assert_eq!(a[0].color, palette::SPEC_LOW);
        assert_eq!(b[0].color, palette::SPEC_HIGH);
    }
}
