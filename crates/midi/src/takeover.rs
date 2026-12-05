//! Soft takeover for absolute controls (volume, EQ, pitch, filter): after a
//! side switch or a change in the software, a fader only acts once it
//! crosses the current value or comes close to it (±3 %), so the sound
//! never jumps. All values normalised 0..1.

/// Tolerance around the current value.
pub const TOLERANCE: f32 = 0.03;

/// Takeover state of one control (for one deck).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Takeover {
    engaged: bool,
    /// Last position of the hardware control.
    last_hw: Option<f32>,
    /// Value this control set last.
    applied: Option<f32>,
}

impl Takeover {
    /// The control moved to `hw`; the software value is `current`. Returns
    /// whether the control acts (and then `hw` should be applied).
    pub fn feed(&mut self, hw: f32, current: f32) -> bool {
        // Changed in the software (GUI, another controller, side switch):
        // pick it up again first.
        if self.engaged
            && self
                .applied
                .is_some_and(|a| (a - current).abs() > TOLERANCE)
        {
            self.engaged = false;
        }
        if !self.engaged {
            let close = (hw - current).abs() <= TOLERANCE;
            let crossed = self
                .last_hw
                .is_some_and(|l| (l - current) * (hw - current) <= 0.0);
            self.engaged = close || crossed;
        }
        self.last_hw = Some(hw);
        if self.engaged {
            self.applied = Some(hw);
        }
        self.engaged
    }

    /// Forget the state (e.g. the side now controls another deck).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_fader_waits_until_it_reaches_the_value() {
        let mut t = Takeover::default();
        // Software at 0.8, the fader comes from below.
        assert!(!t.feed(0.2, 0.8));
        assert!(!t.feed(0.5, 0.8));
        assert!(t.feed(0.85, 0.8), "crossed");
        assert!(t.feed(0.6, 0.85), "follows from now on");
    }

    #[test]
    fn close_enough_acts_at_once_and_software_changes_release() {
        let mut t = Takeover::default();
        assert!(t.feed(0.51, 0.5), "within 3 %");
        assert!(t.feed(0.55, 0.51));
        // The GUI moved the value to 0.1: the fader must catch it again.
        assert!(!t.feed(0.56, 0.1));
        assert!(!t.feed(0.3, 0.1));
        assert!(t.feed(0.09, 0.1));
        // Side switch: forgotten, the new deck's value counts.
        t.reset();
        assert!(!t.feed(0.09, 0.7));
        assert!(t.feed(0.71, 0.7));
    }
}
