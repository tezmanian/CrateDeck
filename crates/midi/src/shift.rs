//! Shift layer. A button pressed while Shift is held belongs to the Shift
//! layer until it is released – even if Shift is let go first. Otherwise a
//! held bend, censor or brake would stay on. No allocation per message: the
//! layer of held buttons is kept in a fixed table.

use crate::{Layer, MidiKey, MidiKind};

/// Which Shift button: one for the whole controller, or one per side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftScope {
    /// `shift`
    All,
    /// `shift.left`
    Left,
    /// `shift.right`
    Right,
}

const SLOTS: usize = 3 * 16 * 128;

fn slot(k: &MidiKey) -> usize {
    let kind = match k.kind {
        MidiKind::Note => 0,
        MidiKind::Cc => 1,
        MidiKind::PitchBend => 2,
    };
    (kind * 16 + (k.channel as usize & 15)) * 128 + (k.number as usize & 127)
}

/// Shift state of a controller.
#[derive(Debug, Clone)]
pub struct ShiftState {
    held: [bool; 3],
    /// Layer a held control was pressed on.
    pressed_on: Box<[Option<Layer>; SLOTS]>,
}

impl Default for ShiftState {
    fn default() -> Self {
        Self {
            held: [false; 3],
            pressed_on: Box::new([None; SLOTS]),
        }
    }
}

impl ShiftState {
    /// A Shift button changed.
    pub fn set_shift(&mut self, scope: ShiftScope, down: bool) {
        self.held[scope as usize] = down;
    }

    /// Is Shift held for a side (0 left, 1 right; `None` = any)?
    pub fn shifted(&self, side: Option<usize>) -> bool {
        self.held[0]
            || match side {
                Some(0) => self.held[1],
                Some(_) => self.held[2],
                None => self.held[1] || self.held[2],
            }
    }

    /// Layer for a message of `key`: a press takes the current Shift state
    /// (of the control's side) and remembers it; the release returns the
    /// layer of its press. Continuous controls use the current state.
    pub fn layer_for(
        &mut self,
        key: &MidiKey,
        pressed: bool,
        button: bool,
        side: Option<usize>,
    ) -> Layer {
        let now = if self.shifted(side) {
            Layer::Shift
        } else {
            Layer::Normal
        };
        if !button {
            return now;
        }
        let s = &mut self.pressed_on[slot(key)];
        if pressed {
            *s = Some(now);
            now
        } else {
            s.take().unwrap_or(now)
        }
    }
}

/// Pick the binding for a layer: on the Shift layer a Shift binding wins,
/// without one the normal binding counts.
pub fn pick<T>(layer: Layer, shift: Option<T>, normal: Option<T>) -> Option<T> {
    match layer {
        Layer::Shift => shift.or(normal),
        Layer::Normal => normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(n: u8) -> MidiKey {
        MidiKey {
            kind: MidiKind::Note,
            channel: 1,
            number: n,
        }
    }

    #[test]
    fn shift_cue_and_release_in_any_order() {
        let mut s = ShiftState::default();
        let cue = note(6);
        // Shift down, cue down, shift up, cue up: the release stays Shift.
        s.set_shift(ShiftScope::All, true);
        assert_eq!(s.layer_for(&cue, true, true, Some(0)), Layer::Shift);
        s.set_shift(ShiftScope::All, false);
        assert_eq!(s.layer_for(&cue, false, true, Some(0)), Layer::Shift);
        // Cue down, shift down, cue up: the release stays Normal.
        assert_eq!(s.layer_for(&cue, true, true, Some(0)), Layer::Normal);
        s.set_shift(ShiftScope::All, true);
        assert_eq!(s.layer_for(&cue, false, true, Some(0)), Layer::Normal);
        // Continuous controls follow the current state.
        assert_eq!(s.layer_for(&note(1), true, false, None), Layer::Shift);
    }

    #[test]
    fn per_side_shift_and_fallback() {
        let mut s = ShiftState::default();
        s.set_shift(ShiftScope::Left, true);
        assert!(s.shifted(Some(0)) && !s.shifted(Some(1)));
        assert_eq!(s.layer_for(&note(7), true, true, Some(1)), Layer::Normal);
        assert_eq!(s.layer_for(&note(8), true, true, Some(0)), Layer::Shift);
        // Shift binding first, else the normal one.
        assert_eq!(pick(Layer::Shift, Some("del"), Some("cue")), Some("del"));
        assert_eq!(pick(Layer::Shift, None, Some("cue")), Some("cue"));
        assert_eq!(pick(Layer::Normal, Some("del"), Some("cue")), Some("cue"));
        assert_eq!(pick::<&str>(Layer::Normal, Some("del"), None), None);
    }
}
