//! Which track is actually heard on the master: the deck whose level after
//! channel fader, crossfader and master volume is the loudest. A new track
//! has to lead for 10 s before the title changes (cueing, quick cuts and
//! scratching do not make the metadata flicker). Automix names the change
//! itself. Pure and tested.

/// Seconds a new track has to lead.
pub const STABLE_SECS: f64 = 10.0;
/// Below this level a deck is not heard (about −50 dB).
const AUDIBLE: f32 = 0.003;
/// The leader keeps the title unless another is this much louder.
const MARGIN: f32 = 1.15;

/// One deck as the master hears it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckLevel {
    /// Library id of the track.
    pub track: u64,
    /// Playing right now.
    pub playing: bool,
    /// Pre-fader peak × channel fader × crossfader × master volume.
    pub level: f32,
}

/// The loudest audible deck's track; the `current` one wins ties.
pub fn loudest(decks: &[Option<DeckLevel>], current: Option<u64>) -> Option<u64> {
    let heard = |d: &DeckLevel| d.playing && d.level > AUDIBLE;
    let best = decks
        .iter()
        .flatten()
        .filter(|d| heard(d))
        .max_by(|a, b| a.level.total_cmp(&b.level))?;
    let now = decks
        .iter()
        .flatten()
        .find(|d| Some(d.track) == current && heard(d));
    match now {
        Some(c) if best.level < c.level * MARGIN => Some(c.track),
        _ => Some(best.track),
    }
}

/// Follows the leading track over time.
#[derive(Debug, Clone, Default)]
pub struct LeadTracker {
    current: Option<u64>,
    candidate: Option<(u64, f64)>,
}

impl LeadTracker {
    /// The track the title shows.
    pub fn current(&self) -> Option<u64> {
        self.current
    }

    /// Feed the levels at time `now_s`. Returns a track when the title
    /// changes.
    pub fn update(&mut self, now_s: f64, decks: &[Option<DeckLevel>]) -> Option<u64> {
        let lead = loudest(decks, self.current);
        match lead {
            Some(t) if Some(t) != self.current => {
                // The very first title does not have to wait.
                if self.current.is_none() {
                    return self.set(t);
                }
                match self.candidate {
                    Some((c, since)) if c == t => {
                        if now_s - since >= STABLE_SECS {
                            return self.set(t);
                        }
                    }
                    _ => self.candidate = Some((t, now_s)),
                }
                None
            }
            // Silence or still the same: forget the challenger.
            _ => {
                self.candidate = None;
                None
            }
        }
    }

    /// Automix moved on: the new track counts at once.
    pub fn force(&mut self, track: u64) -> Option<u64> {
        if Some(track) == self.current {
            return None;
        }
        self.set(track)
    }

    fn set(&mut self, t: u64) -> Option<u64> {
        self.current = Some(t);
        self.candidate = None;
        Some(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(track: u64, level: f32) -> Option<DeckLevel> {
        Some(DeckLevel {
            track,
            playing: true,
            level,
        })
    }

    #[test]
    fn loudest_audible_deck_with_a_margin_for_the_current_one() {
        assert_eq!(loudest(&[d(1, 0.5), d(2, 0.2)], None), Some(1));
        assert_eq!(
            loudest(&[d(1, 0.5), d(2, 0.55)], Some(1)),
            Some(1),
            "margin"
        );
        assert_eq!(loudest(&[d(1, 0.2), d(2, 0.55)], Some(1)), Some(2));
        let stopped = Some(DeckLevel {
            track: 3,
            playing: false,
            level: 0.9,
        });
        assert_eq!(loudest(&[stopped, d(2, 0.001)], None), None, "not heard");
        assert_eq!(loudest(&[None, None], Some(1)), None);
    }

    #[test]
    fn a_new_track_must_lead_for_ten_seconds() {
        let mut t = LeadTracker::default();
        assert_eq!(t.update(0.0, &[d(1, 0.5)]), Some(1), "first one at once");
        // A quick crossfader cut to B and back changes nothing.
        assert_eq!(t.update(5.0, &[d(1, 0.0), d(2, 0.5)]), None);
        assert_eq!(t.update(6.0, &[d(1, 0.5), d(2, 0.1)]), None);
        // B takes over for real.
        assert_eq!(t.update(7.0, &[d(1, 0.1), d(2, 0.5)]), None);
        assert_eq!(t.update(16.9, &[d(1, 0.1), d(2, 0.5)]), None);
        assert_eq!(t.update(17.0, &[d(1, 0.1), d(2, 0.5)]), Some(2));
        assert_eq!(t.update(18.0, &[d(2, 0.5)]), None, "same");
        // Silence keeps the last title.
        assert_eq!(t.update(40.0, &[d(2, 0.0)]), None);
        assert_eq!(t.current(), Some(2));
        // Automix says so directly.
        assert_eq!(t.force(7), Some(7));
        assert_eq!(t.force(7), None);
    }
}
