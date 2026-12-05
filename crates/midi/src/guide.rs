//! Guided learning: a mapping file can list the controls of a device in
//! order (`[[guide]]`). CrateDeck asks for one control after the other and
//! takes the MIDI numbers from the real device – nothing is guessed. The
//! result is a complete mapping with the device's real numbers.
//!
//! Pure state machine: feed it parsed messages, it decides when a step is
//! recognised; the UI moves on ("next", "skip", "back").

use serde::{Deserialize, Serialize};

use crate::{Binding, ControlMode, Layer, Mapping, MidiEvent, MidiKey, MidiKind, RelEncoding};

/// One control of the device to learn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuideStep {
    /// What to touch (German), e.g. "PLAY links".
    pub label: String,
    /// Same in English.
    pub label_en: String,
    /// Target it gets.
    pub target: String,
    /// Kind of control.
    pub mode: ControlMode,
    /// Learned while Shift is held.
    #[serde(default)]
    pub layer: Layer,
    /// The device handles it itself: recorded as `ignore`.
    #[serde(default)]
    pub ignore: bool,
    /// The device may not have it (can be skipped).
    #[serde(default)]
    pub optional: bool,
    /// LED state to test on this button's note after learning (the user
    /// confirms that the LED lights).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub led: Option<String>,
}

/// What the step recognised so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Found {
    /// The control.
    pub key: Option<MidiKey>,
    /// 14-bit partner (CC number of the low 7 bits).
    pub lsb: Option<u8>,
    /// Encoder coding seen.
    pub encoding: Option<RelEncoding>,
    /// Messages seen for this control.
    pub count: u32,
    /// A button was pressed and released.
    pub released: bool,
}

/// Guess the coding of a relative encoder from one raw value: small steps
/// around 0/128 are two's complement, around 64 offset coding.
pub fn encoding_of(raw: u8) -> Option<RelEncoding> {
    match raw {
        1..=15 | 113..=127 => Some(RelEncoding::TwosComplement),
        49..=63 | 65..=79 => Some(RelEncoding::Offset64),
        _ => None,
    }
}

/// A running guided learn.
#[derive(Debug, Clone)]
pub struct Guide {
    /// The steps.
    pub steps: Vec<GuideStep>,
    /// Current step.
    pub index: usize,
    /// Result per step (None = skipped / not done).
    pub results: Vec<Option<Binding>>,
    /// LEDs confirmed per step.
    pub leds: Vec<bool>,
    /// The current step so far.
    pub found: Found,
    /// Keys of Shift buttons (never taken for other steps).
    shift_keys: Vec<MidiKey>,
}

impl Guide {
    /// Start with the steps of a mapping.
    pub fn new(steps: Vec<GuideStep>) -> Self {
        let n = steps.len();
        Self {
            steps,
            index: 0,
            results: vec![None; n],
            leds: vec![false; n],
            found: Found::default(),
            shift_keys: Vec::new(),
        }
    }

    /// The current step.
    pub fn step(&self) -> Option<&GuideStep> {
        self.steps.get(self.index)
    }

    /// All steps done.
    pub fn finished(&self) -> bool {
        self.index >= self.steps.len()
    }

    /// Feed a message. Returns `true` when the current step is recognised
    /// well enough to go on (buttons: pressed and released; faders and
    /// knobs: a few messages; encoders: the coding is known).
    pub fn feed(&mut self, ev: &MidiEvent) -> bool {
        let Some(step) = self.steps.get(self.index) else {
            return false;
        };
        if self.shift_keys.contains(&ev.key) && step.target != "shift" {
            return false; // holding Shift for a Shift-layer step
        }
        // A control learned before (other than this step) is not taken again,
        // except on the Shift layer (same button, other function).
        let taken = self.results.iter().enumerate().any(|(i, r)| {
            i != self.index
                && r.as_ref()
                    .is_some_and(|b| b.key == ev.key && b.layer == step.layer)
        });
        if taken {
            return false;
        }
        let f = &mut self.found;
        match step.mode {
            ControlMode::Button => {
                if f.key.is_none() && ev.pressed {
                    f.key = Some(ev.key);
                }
                if f.key == Some(ev.key) {
                    f.count += 1;
                    if !ev.pressed {
                        f.released = true;
                    }
                }
                f.released
            }
            ControlMode::Absolute => {
                match f.key {
                    None => f.key = Some(ev.key),
                    Some(k)
                        if k != ev.key
                            && k.kind == MidiKind::Cc
                            && ev.key.kind == MidiKind::Cc
                            && ev.key.channel == k.channel
                            && ev.key.number == k.number + 32 =>
                    {
                        f.lsb = Some(ev.key.number);
                        return false;
                    }
                    Some(k) if k.kind == MidiKind::Cc && ev.key.number + 32 == k.number => {
                        // The low half came first: swap.
                        f.lsb = Some(k.number);
                        f.key = Some(ev.key);
                    }
                    _ => {}
                }
                if f.key == Some(ev.key) {
                    f.count += 1;
                }
                f.count >= 8
            }
            ControlMode::Relative => {
                if f.key.is_none() {
                    f.key = Some(ev.key);
                }
                if f.key == Some(ev.key) {
                    f.count += 1;
                    if f.encoding.is_none() {
                        f.encoding = encoding_of(ev.raw);
                    }
                }
                f.encoding.is_some() && f.count >= 6
            }
        }
    }

    /// Take what was found for the current step and go to the next.
    pub fn accept(&mut self, led_ok: bool) {
        let Some(step) = self.steps.get(self.index) else {
            return;
        };
        if let Some(key) = self.found.key {
            let mut b = Binding::new(key, &step.target, step.mode);
            b.layer = step.layer;
            b.ignore = step.ignore;
            b.cc_lsb = self.found.lsb;
            if let Some(e) = self.found.encoding {
                b.encoding = e;
            }
            if step.target == "shift" || step.target.starts_with("shift.") {
                self.shift_keys.push(key);
            }
            self.results[self.index] = Some(b);
            self.leds[self.index] = led_ok && step.led.is_some();
        }
        self.next();
    }

    /// Skip the current step.
    pub fn skip(&mut self) {
        if let Some(r) = self.results.get_mut(self.index) {
            *r = None;
        }
        self.next();
    }

    /// Back to the previous step (to learn it again).
    pub fn back(&mut self) {
        self.index = self.index.saturating_sub(1);
        self.found = Found::default();
    }

    fn next(&mut self) {
        self.index += 1;
        self.found = Found::default();
    }

    /// The learned mapping: `base` (name, devices, palette, …) with the
    /// learned bindings and the confirmed LEDs.
    pub fn mapping(&self, base: &Mapping, source: &str) -> Mapping {
        let mut m = base.clone();
        m.bindings = self.results.iter().flatten().cloned().collect();
        m.outputs = self
            .results
            .iter()
            .zip(&self.steps)
            .zip(&self.leds)
            .filter(|(_, ok)| **ok)
            .filter_map(|((r, s), _)| {
                let b = r.as_ref()?;
                let mut key = b.key;
                key.channel += 1; // outputs use channels 1..16
                let mut o = crate::OutputBinding::new(s.led.as_deref()?, key, 127, 0);
                o.layer = b.layer;
                Some(o)
            })
            .collect();
        m.guide = base.guide.clone();
        m.source = source.to_string();
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn step(target: &str, mode: ControlMode) -> GuideStep {
        GuideStep {
            label: target.into(),
            label_en: target.into(),
            target: target.into(),
            mode,
            layer: Layer::Normal,
            ignore: false,
            optional: false,
            led: None,
        }
    }

    #[test]
    fn learns_buttons_faders_encoders_and_shift() {
        let mut shift_cue = step("side1.cue_delete", ControlMode::Button);
        shift_cue.layer = Layer::Shift;
        let mut play = step("side1.play", ControlMode::Button);
        play.led = Some("side1.play".into());
        let mut master = step("mixer.master", ControlMode::Absolute);
        master.ignore = true;
        let mut g = Guide::new(vec![
            step("shift", ControlMode::Button),
            play,
            step("side1.cue", ControlMode::Button),
            shift_cue,
            step("side1.pitch", ControlMode::Absolute),
            step("side1.jog", ControlMode::Relative),
            master,
        ]);
        let feed = |g: &mut Guide, b: &[u8]| g.feed(&parse(b).unwrap());
        // Shift.
        assert!(!feed(&mut g, &[0x91, 0x04, 127]));
        assert!(feed(&mut g, &[0x91, 0x04, 0]));
        g.accept(false);
        // Play: the LED was confirmed.
        feed(&mut g, &[0x91, 0x07, 127]);
        assert!(feed(&mut g, &[0x91, 0x07, 0]));
        g.accept(true);
        // Cue.
        feed(&mut g, &[0x91, 0x06, 127]);
        feed(&mut g, &[0x91, 0x06, 0]);
        g.accept(false);
        // Shift + Cue: the held Shift is not taken, Cue is taken again on
        // the Shift layer.
        assert!(!feed(&mut g, &[0x91, 0x04, 127]));
        feed(&mut g, &[0x91, 0x06, 127]);
        assert!(feed(&mut g, &[0x91, 0x06, 0]));
        g.accept(false);
        // Pitch: 14-bit pair.
        for v in 0..8u8 {
            feed(&mut g, &[0xB1, 0x08, v]);
            feed(&mut g, &[0xB1, 0x28, 0]);
        }
        g.accept(false);
        // Jog: two's complement.
        for _ in 0..6 {
            feed(&mut g, &[0xB1, 0x0A, 1]);
        }
        g.accept(false);
        // Master: skipped (device without it would skip; here learned).
        g.skip();
        assert!(g.finished());
        let m = g.mapping(
            &Mapping {
                name: "Dev".into(),
                devices: vec!["Dev".into()],
                ..Default::default()
            },
            "guided",
        );
        assert_eq!(m.bindings.len(), 6);
        assert_eq!(m.devices, vec!["Dev".to_string()]);
        let cue_del = m
            .bindings
            .iter()
            .find(|b| b.target == "side1.cue_delete")
            .unwrap();
        assert_eq!(cue_del.key.number, 0x06);
        assert_eq!(cue_del.layer, Layer::Shift);
        let pitch = m
            .bindings
            .iter()
            .find(|b| b.target == "side1.pitch")
            .unwrap();
        assert_eq!((pitch.key.number, pitch.cc_lsb), (0x08, Some(0x28)));
        let jog = m.bindings.iter().find(|b| b.target == "side1.jog").unwrap();
        assert_eq!(jog.encoding, RelEncoding::TwosComplement);
        assert_eq!(m.outputs.len(), 1, "only the confirmed LED");
        assert_eq!(m.outputs[0].message(true), [0x91, 0x07, 127]);
        assert_eq!(m.source, "guided");
    }

    #[test]
    fn encoder_codings() {
        assert_eq!(encoding_of(1), Some(RelEncoding::TwosComplement));
        assert_eq!(encoding_of(127), Some(RelEncoding::TwosComplement));
        assert_eq!(encoding_of(65), Some(RelEncoding::Offset64));
        assert_eq!(encoding_of(63), Some(RelEncoding::Offset64));
        assert_eq!(encoding_of(40), None);
    }
}
