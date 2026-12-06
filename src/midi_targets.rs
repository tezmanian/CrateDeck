//! MIDI targets parsed once when a mapping is loaded, so the MIDI thread
//! never splits strings per message. Target names (see `docs/mappings.md`):
//!
//! * `deck1.play` … `deck4.*` – decks; deck 1/2 bindings follow the side
//!   switch like before (A↔C, B↔D),
//! * `side1.*` / `side2.*` – the deck the left/right side controls now,
//!   plus `sideN.pad_k`, `sideN.pad_mode.<mode>`, `sideN.load`,
//! * `mixer.*`, `fxN.*`, `sampler.*`, `library.*`, `shift`, `shift.left`,
//!   `shift.right`.

use core_audio::dsp::{eq_gain_to_knob, trim_gain_to_knob};

use crate::control::{Ctl, STEM_IDS};
use crate::shortcuts::{Action, DeckAction};
use crate::ui::deck::PadMode;

/// A deck in a target: fixed, or the deck a controller side controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeckRef {
    /// Deck C or D (0-based index).
    Fixed(usize),
    /// Side 0 (left: A or C) or 1 (right: B or D).
    Side(usize),
}

impl DeckRef {
    /// The deck right now.
    pub fn deck(self, ctl: &Ctl) -> usize {
        match self {
            DeckRef::Fixed(d) => d,
            DeckRef::Side(s) => ctl.side_deck(s),
        }
    }
}

/// A continuous deck control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cont {
    /// Channel fader.
    Volume,
    /// Trim.
    Gain,
    /// EQ high.
    EqHigh,
    /// EQ mid.
    EqMid,
    /// EQ low.
    EqLow,
    /// Filter / channel FX.
    Filter,
    /// Pitch fader.
    Pitch,
    /// Jog wheel (relative): touched = scratch, else bend.
    Jog,
    /// Jog wheel edge (relative): always pitch bend.
    JogBend,
    /// Jog wheel (relative): fast winding (Shift + jog on some devices).
    JogSeek,
    /// Key shift −6 … +6.
    KeyShift,
    /// Stem volume.
    StemVolume(usize),
    /// Stem filter.
    StemFilter(usize),
}

/// A mixer or global control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Global {
    /// Crossfader.
    Crossfader,
    /// Master volume.
    Master,
    /// Headphone cue/master mix.
    CueMix,
    /// Headphone volume.
    CueVolume,
    /// Sampler volume.
    SamplerVolume,
    /// Sampler filter.
    SamplerFilter,
    /// FX unit dry/wet.
    FxWet(usize),
    /// FX unit parameter.
    FxParam(usize),
}

/// A parsed target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    /// Nothing (Shift buttons, ignored controls).
    None,
    /// An action with a fixed deck (deck 1/2 follow the side switch).
    Action(Action),
    /// A deck action on the deck of a side.
    Side(usize, DeckAction),
    /// A continuous deck control.
    Deck(DeckRef, Cont),
    /// A mixer/global control.
    Global(Global),
    /// Performance pad k (0-based) of a side, as the pad mode says.
    Pad(usize, usize),
    /// Switch the pad mode of a side.
    PadMode(usize, PadMode),
    /// Load the selected track onto the deck of a side.
    Load(usize),
    /// Library browse encoder (relative).
    Browse,
}

fn cont(name: &str) -> Option<Cont> {
    Some(match name {
        "volume" => Cont::Volume,
        "gain" => Cont::Gain,
        "eq_high" => Cont::EqHigh,
        "eq_mid" => Cont::EqMid,
        "eq_low" => Cont::EqLow,
        "filter" => Cont::Filter,
        "pitch" => Cont::Pitch,
        "jog" => Cont::Jog,
        "jog_bend" => Cont::JogBend,
        "jog_seek" => Cont::JogSeek,
        "key_shift" => Cont::KeyShift,
        r => {
            let r = r.strip_prefix("stem_")?;
            let k = STEM_IDS
                .iter()
                .position(|id| r.starts_with(&format!("{id}_")))?;
            match &r[STEM_IDS[k].len() + 1..] {
                "volume" => Cont::StemVolume(k),
                "filter" => Cont::StemFilter(k),
                _ => return None,
            }
        }
    })
}

/// Parse a target name (`None` = unknown).
pub fn parse(t: &str) -> Option<Target> {
    match t {
        "none" | "shift" | "shift.left" | "shift.right" => return Some(Target::None),
        "library.browse" => return Some(Target::Browse),
        "load_to_side1" => return Some(Target::Load(0)),
        "load_to_side2" => return Some(Target::Load(1)),
        "mixer.crossfader" => return Some(Target::Global(Global::Crossfader)),
        "mixer.master" => return Some(Target::Global(Global::Master)),
        "mixer.cue_mix" => return Some(Target::Global(Global::CueMix)),
        "mixer.cue_volume" => return Some(Target::Global(Global::CueVolume)),
        "sampler.volume" => return Some(Target::Global(Global::SamplerVolume)),
        "sampler.filter" => return Some(Target::Global(Global::SamplerFilter)),
        _ => {}
    }
    if let Some(rest) = t.strip_prefix("fx") {
        if let Some((n, what)) = rest.split_once('.') {
            if let Ok(u) = n.parse::<usize>() {
                if (1..=core_audio::NUM_FX_UNITS).contains(&u) {
                    match what {
                        "wet" => return Some(Target::Global(Global::FxWet(u - 1))),
                        "param" => return Some(Target::Global(Global::FxParam(u - 1))),
                        _ => {}
                    }
                }
            }
        }
    }
    for s in 0..2 {
        if let Some(rest) = t.strip_prefix(&format!("side{}.", s + 1)) {
            if let Some(m) = rest.strip_prefix("pad_mode.") {
                return crate::pads::mode_from_id(m).map(|m| Target::PadMode(s, m));
            }
            if let Some(k) = rest.strip_prefix("pad_") {
                let k: usize = k.parse().ok()?;
                return (1..=8).contains(&k).then_some(Target::Pad(s, k - 1));
            }
            if rest == "load" {
                return Some(Target::Load(s));
            }
            if let Some(c) = cont(rest) {
                return Some(Target::Deck(DeckRef::Side(s), c));
            }
            return match Action::from_id(&format!("deck{}.{rest}", s + 1)) {
                Some(Action::Deck(_, a)) => Some(Target::Side(s, a)),
                _ => None,
            };
        }
    }
    for d in 0..core_audio::NUM_DECKS {
        if let Some(rest) = t.strip_prefix(&format!("deck{}.", d + 1)) {
            if let Some(c) = cont(rest) {
                let r = if d < 2 {
                    DeckRef::Side(d)
                } else {
                    DeckRef::Fixed(d)
                };
                return Some(Target::Deck(r, c));
            }
        }
    }
    Action::from_id(t).map(Target::Action)
}

impl Ctl {
    /// Current value of a continuous deck control, normalised 0..1 like
    /// the hardware sends it (for soft takeover); `None` = no takeover.
    pub fn cont_value(&self, d: usize, c: Cont) -> Option<f32> {
        let p = &self.engine.shared.decks[d];
        Some(match c {
            Cont::Volume => p.fader.get(),
            Cont::Gain => trim_gain_to_knob(p.gain.get()),
            Cont::EqHigh => eq_gain_to_knob(p.eq[2].get()),
            Cont::EqMid => eq_gain_to_knob(p.eq[1].get()),
            Cont::EqLow => eq_gain_to_knob(p.eq[0].get()),
            Cont::Filter => (p.filter.get() + 1.0) * 0.5,
            Cont::Pitch => (p.pitch.get() + 1.0) * 0.5,
            Cont::StemVolume(k) => p.stems[k].get(),
            Cont::StemFilter(k) => (p.stem_filter[k].get() + 1.0) * 0.5,
            Cont::Jog | Cont::JogBend | Cont::JogSeek | Cont::KeyShift => return None,
        })
    }

    /// Current value of a global control (0..1), for soft takeover.
    pub fn global_value(&self, g: Global) -> Option<f32> {
        let sh = &self.engine.shared;
        Some(match g {
            Global::Crossfader => (sh.mixer.crossfader.get() + 1.0) * 0.5,
            Global::SamplerVolume => sh.sampler.volume.get(),
            Global::FxWet(u) => sh.fx[u].wet.get(),
            Global::FxParam(u) => sh.fx[u].param.get(),
            Global::SamplerFilter | Global::Master | Global::CueMix | Global::CueVolume => {
                return None
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_parsed_once() {
        assert_eq!(parse("side1.play"), Some(Target::Side(0, DeckAction::Play)));
        assert_eq!(
            parse("side2.eq_low"),
            Some(Target::Deck(DeckRef::Side(1), Cont::EqLow))
        );
        assert_eq!(
            parse("side1.jog"),
            Some(Target::Deck(DeckRef::Side(0), Cont::Jog))
        );
        assert_eq!(parse("side2.pad_4"), Some(Target::Pad(1, 3)));
        assert_eq!(parse("side1.pad_9"), None);
        assert_eq!(
            parse("side1.pad_mode.sampler"),
            Some(Target::PadMode(0, PadMode::Sampler))
        );
        assert_eq!(parse("side2.load"), Some(Target::Load(1)));
        assert_eq!(parse("load_to_side1"), Some(Target::Load(0)));
        assert_eq!(
            parse("deck1.volume"),
            Some(Target::Deck(DeckRef::Side(0), Cont::Volume)),
            "deck 1 follows the side switch as before"
        );
        assert_eq!(
            parse("deck3.stem_drums_filter"),
            Some(Target::Deck(DeckRef::Fixed(2), Cont::StemFilter(1)))
        );
        assert_eq!(
            parse("mixer.crossfader"),
            Some(Target::Global(Global::Crossfader))
        );
        assert_eq!(parse("fx2.wet"), Some(Target::Global(Global::FxWet(1))));
        assert_eq!(
            parse("deck2.play"),
            Some(Target::Action(Action::Deck(1, DeckAction::Play)))
        );
        assert_eq!(parse("shift.left"), Some(Target::None));
        assert_eq!(parse("library.browse"), Some(Target::Browse));
        assert_eq!(parse("nonsense.x"), None);
    }
}
