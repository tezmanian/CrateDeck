//! A mapping prepared for the MIDI thread: targets are parsed once when the
//! mapping is loaded (into the application's target type `T`), controls are
//! looked up by key, Shift layers, 14-bit pairs and soft takeover are
//! handled here. Nothing is allocated per message.

use std::collections::HashMap;

use crate::fourteen::Pair;
use crate::shift::{ShiftScope, ShiftState};
use crate::takeover::Takeover;
use crate::{Binding, ControlMode, Layer, Mapping, MidiEvent, MidiKey, MidiKind};

/// Decks a soft-takeover state is kept for.
pub const DECKS: usize = 4;

/// One prepared binding.
#[derive(Debug, Clone)]
pub struct Entry<T> {
    /// The binding as written in the mapping.
    pub binding: Binding,
    /// Parsed target.
    pub target: T,
    /// Controller side the control belongs to (0 left, 1 right), if any.
    pub side: Option<usize>,
    /// This control is a Shift button.
    pub shift: Option<ShiftScope>,
}

/// What a message did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Index of the entry.
    pub entry: usize,
    /// Button pressed (buttons), or value ≥ 0.5.
    pub pressed: bool,
    /// Absolute value 0..1 (14-bit pairs merged).
    pub value: f32,
    /// Relative steps (encoders).
    pub steps: i32,
    /// Layer the message was taken on.
    pub layer: Layer,
}

/// Result of a message for the monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// No binding for the control.
    Unbound,
    /// Bound, but marked `ignore` (the device handles it itself).
    Ignored,
    /// Half of a 14-bit pair: waiting for the other half.
    Pending,
    /// Shift button.
    Shift,
    /// Acted: the first entry.
    Bound(usize),
}

#[derive(Debug, Clone, Copy)]
enum Part {
    Main,
    Lsb,
}

/// Side from a target name (`side1.` / `deck1.` / `deck3.` = left).
pub fn side_of(target: &str) -> Option<usize> {
    let (head, _) = target.split_once('.')?;
    match head {
        "side1" | "deck1" | "deck3" => Some(0),
        "side2" | "deck2" | "deck4" => Some(1),
        _ => None,
    }
}

fn shift_scope(target: &str) -> Option<ShiftScope> {
    match target {
        "shift" => Some(ShiftScope::All),
        "shift.left" => Some(ShiftScope::Left),
        "shift.right" => Some(ShiftScope::Right),
        _ => None,
    }
}

/// A prepared mapping with the state of the controls.
#[derive(Debug, Clone)]
pub struct Router<T> {
    /// The mapping.
    pub mapping: Mapping,
    /// Prepared bindings (same order as `mapping.bindings`, unknown targets
    /// left out).
    pub entries: Vec<Entry<T>>,
    by_key: HashMap<MidiKey, Vec<(usize, Part)>>,
    shift: ShiftState,
    pairs: Vec<Pair>,
    takeover: Vec<[Takeover; DECKS]>,
}

impl<T: Clone> Router<T> {
    /// Prepare `mapping`; `parse` turns a target name into `T` (None =
    /// unknown target, the binding is skipped).
    pub fn new(mapping: Mapping, parse: impl Fn(&str) -> Option<T>) -> Self {
        let mut entries = Vec::new();
        let mut by_key: HashMap<MidiKey, Vec<(usize, Part)>> = HashMap::new();
        for b in &mapping.bindings {
            let shift = shift_scope(&b.target);
            let target = match (shift, parse(&b.target)) {
                (_, Some(t)) => t,
                (Some(_), None) => match parse("none") {
                    Some(t) => t,
                    None => continue,
                },
                (None, None) => {
                    if !b.ignore {
                        tracing::warn!("MIDI-Ziel unbekannt: {}", b.target);
                        continue;
                    }
                    match parse("none") {
                        Some(t) => t,
                        None => continue,
                    }
                }
            };
            let i = entries.len();
            by_key.entry(b.key).or_default().push((i, Part::Main));
            if let Some(l) = b.cc_lsb {
                let k = MidiKey {
                    kind: MidiKind::Cc,
                    channel: b.key.channel,
                    number: l,
                };
                by_key.entry(k).or_default().push((i, Part::Lsb));
            }
            entries.push(Entry {
                binding: b.clone(),
                target,
                side: side_of(&b.target),
                shift,
            });
        }
        let n = entries.len();
        Self {
            mapping,
            entries,
            by_key,
            shift: ShiftState::default(),
            pairs: vec![Pair::default(); n],
            takeover: vec![[Takeover::default(); DECKS]; n],
        }
    }

    /// Is any Shift held (for a side)?
    pub fn shifted(&self, side: Option<usize>) -> bool {
        self.shift.shifted(side)
    }

    /// Handle a message: `act` is called for every binding that acts.
    pub fn handle(&mut self, ev: &MidiEvent, mut act: impl FnMut(&Entry<T>, Hit)) -> Outcome {
        let Some(list) = self.by_key.get(&ev.key) else {
            return Outcome::Unbound;
        };
        // Shift buttons first.
        for (i, _) in list {
            if let Some(scope) = self.entries[*i].shift {
                self.shift.set_shift(scope, ev.pressed);
                return Outcome::Shift;
            }
        }
        let first = list[0].0;
        let e0 = &self.entries[first];
        if list.iter().all(|(i, _)| self.entries[*i].binding.ignore) {
            return Outcome::Ignored;
        }
        let button = e0.binding.mode == ControlMode::Button;
        let layer = self.shift.layer_for(&ev.key, ev.pressed, button, e0.side);
        // Shift binding first, else the normal one.
        let has = |l: Layer| {
            list.iter().any(|(i, _)| {
                self.entries[*i].binding.layer == l && !self.entries[*i].binding.ignore
            })
        };
        let want = if layer == Layer::Shift && !has(Layer::Shift) {
            Layer::Normal
        } else {
            layer
        };
        let mut outcome = Outcome::Unbound;
        for (i, part) in list.iter().copied() {
            let e = &self.entries[i];
            if e.binding.ignore || e.binding.layer != want {
                continue;
            }
            let value = if e.binding.cc_lsb.is_some() {
                let v = match part {
                    Part::Main => self.pairs[i].msb(ev.raw),
                    Part::Lsb => self.pairs[i].lsb(ev.raw),
                };
                match v {
                    Some(v) => v,
                    None => {
                        if outcome == Outcome::Unbound {
                            outcome = Outcome::Pending;
                        }
                        continue;
                    }
                }
            } else {
                ev.value
            };
            let (value, steps) = if e.binding.invert {
                (1.0 - value, -e.binding.encoding.decode(ev.raw))
            } else {
                (value, e.binding.encoding.decode(ev.raw))
            };
            let hit = Hit {
                entry: i,
                pressed: if button { ev.pressed } else { value >= 0.5 },
                value,
                steps,
                layer,
            };
            act(e, hit);
            if !matches!(outcome, Outcome::Bound(_)) {
                outcome = Outcome::Bound(i);
            }
        }
        outcome
    }

    /// Forget all soft-takeover states (a side now controls another deck).
    pub fn reset_takeover(&mut self) {
        for t in self.takeover.iter_mut().flatten() {
            t.reset();
        }
    }

    /// Soft takeover of an absolute control for `deck`: does the hardware
    /// value `hw` act, given the current software value? Bindings with
    /// `soft_takeover = false` always act.
    pub fn takeover(&mut self, entry: usize, deck: usize, hw: f32, current: f32) -> bool {
        let Some(e) = self.entries.get(entry) else {
            return true;
        };
        if !e.binding.soft_takeover || e.binding.mode != ControlMode::Absolute {
            return true;
        }
        self.takeover[entry][deck % DECKS].feed(hw, current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[derive(Debug, Clone, PartialEq)]
    enum T {
        Name(String),
        None,
    }

    fn router(m: Mapping) -> Router<T> {
        Router::new(m, |s| {
            if s == "none" {
                Some(T::None)
            } else if s.contains("unknown") {
                None
            } else {
                Some(T::Name(s.to_string()))
            }
        })
    }

    fn key(kind: MidiKind, n: u8) -> MidiKey {
        MidiKey {
            kind,
            channel: 1,
            number: n,
        }
    }

    fn names(r: &mut Router<T>, bytes: &[u8]) -> Vec<(String, bool, f32)> {
        let mut v = Vec::new();
        let ev = parse(bytes).unwrap();
        r.handle(&ev, |e, h| {
            if let T::Name(n) = &e.target {
                v.push((n.clone(), h.pressed, h.value));
            }
        });
        v
    }

    fn mapping() -> Mapping {
        let n = |x| key(MidiKind::Note, x);
        let mut shift_cue = Binding::new(n(6), "side1.cue_delete", ControlMode::Button);
        shift_cue.layer = Layer::Shift;
        let mut fader = Binding::new(key(MidiKind::Cc, 8), "side1.pitch", ControlMode::Absolute);
        fader.cc_lsb = Some(40);
        let mut master = Binding::new(key(MidiKind::Cc, 9), "mixer.master", ControlMode::Absolute);
        master.ignore = true;
        Mapping {
            name: "t".into(),
            bindings: vec![
                Binding::new(n(4), "shift", ControlMode::Button),
                Binding::new(n(6), "side1.cue", ControlMode::Button),
                shift_cue,
                Binding::new(n(7), "side1.play", ControlMode::Button),
                fader,
                master,
                Binding::new(n(9), "unknown.thing", ControlMode::Button),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn shift_layers_and_fallback() {
        let mut r = router(mapping());
        assert_eq!(r.entries.len(), 6, "unknown target skipped");
        assert_eq!(
            names(&mut r, &[0x91, 6, 127]),
            vec![("side1.cue".into(), true, 1.0)]
        );
        assert_eq!(
            names(&mut r, &[0x91, 6, 0]),
            vec![("side1.cue".into(), false, 0.0)]
        );
        // Shift + Cue → the Shift binding; released after Shift → still Shift.
        names(&mut r, &[0x91, 4, 127]);
        assert_eq!(names(&mut r, &[0x91, 6, 127])[0].0, "side1.cue_delete");
        names(&mut r, &[0x91, 4, 0]);
        assert_eq!(names(&mut r, &[0x91, 6, 0])[0].0, "side1.cue_delete");
        // Shift + Play (no Shift binding) → normal Play.
        names(&mut r, &[0x91, 4, 127]);
        assert_eq!(names(&mut r, &[0x91, 7, 127])[0].0, "side1.play");
    }

    #[test]
    fn fourteen_bit_ignored_and_unbound() {
        let mut r = router(mapping());
        let ev = parse(&[0xB1, 8, 64]).unwrap();
        assert_eq!(r.handle(&ev, |_, _| {}), Outcome::Pending);
        let v = names(&mut r, &[0xB1, 40, 0]);
        assert!((v[0].2 - 8192.0 / 16383.0).abs() < 1e-6);
        let ev = parse(&[0xB1, 9, 30]).unwrap();
        assert_eq!(r.handle(&ev, |_, _| panic!("ignored")), Outcome::Ignored);
        let ev = parse(&[0xB1, 99, 30]).unwrap();
        assert_eq!(r.handle(&ev, |_, _| {}), Outcome::Unbound);
        // Soft takeover per deck.
        assert!(!r.takeover(4, 0, 0.1, 0.9));
        assert!(r.takeover(4, 0, 0.9, 0.9));
        assert!(!r.takeover(4, 2, 0.9, 0.2), "deck C has its own state");
    }

    #[test]
    fn sides_from_target_names() {
        assert_eq!(side_of("side1.play"), Some(0));
        assert_eq!(side_of("deck4.cue"), Some(1));
        assert_eq!(side_of("mixer.crossfader"), None);
        assert_eq!(side_of("shift"), None);
    }
}
