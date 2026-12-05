//! LED feedback: values are only sent when they change, at most about 30
//! times per second per LED, and blinking LEDs share one phase.

/// Shortest time between two messages to the same LED (ms) – about 30 Hz.
pub const MIN_INTERVAL_MS: u64 = 33;

/// Half period of blinking (ms): on 300 ms, off 300 ms.
pub const BLINK_HALF_MS: u64 = 300;

/// The common blink phase: `true` = lit.
pub fn blink_on(now_ms: u64) -> bool {
    (now_ms / BLINK_HALF_MS).is_multiple_of(2)
}

/// What was sent to each LED.
#[derive(Debug, Clone, Default)]
pub struct LedSender {
    sent: Vec<Option<u8>>,
    at: Vec<u64>,
}

impl LedSender {
    /// For `n` LEDs.
    pub fn new(n: usize) -> Self {
        Self {
            sent: vec![None; n],
            at: vec![0; n],
        }
    }

    /// Forget what was sent: the next update sets every LED (after
    /// connecting).
    pub fn reset(&mut self) {
        self.sent.iter_mut().for_each(|s| *s = None);
        self.at.iter_mut().for_each(|a| *a = 0);
    }

    /// Wanted values of all LEDs at `now_ms`: pushes `(led, value)` for those
    /// to send now (changed and not sent within the last 33 ms).
    pub fn update(&mut self, now_ms: u64, wanted: &[u8], out: &mut Vec<(usize, u8)>) {
        if self.sent.len() != wanted.len() {
            *self = Self::new(wanted.len());
        }
        for (i, w) in wanted.iter().enumerate() {
            let first = self.sent[i].is_none();
            if self.sent[i] == Some(*w) {
                continue;
            }
            if !first && now_ms.saturating_sub(self.at[i]) < MIN_INTERVAL_MS {
                continue; // sent again on a later update
            }
            self.sent[i] = Some(*w);
            self.at[i] = now_ms;
            out.push((i, *w));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_and_at_most_thirty_per_second() {
        let mut s = LedSender::new(3);
        let mut out = Vec::new();
        s.update(1000, &[127, 0, 0], &mut out);
        assert_eq!(out.len(), 3, "all LEDs once after connecting");
        out.clear();
        s.update(1010, &[127, 0, 0], &mut out);
        assert!(out.is_empty(), "nothing changed");
        s.update(1020, &[0, 0, 0], &mut out);
        assert!(out.is_empty(), "too soon after the last message to LED 0");
        s.update(1040, &[0, 0, 5], &mut out);
        assert_eq!(out, vec![(0, 0), (2, 5)]);
        out.clear();
        s.reset();
        s.update(1050, &[0, 0, 5], &mut out);
        assert_eq!(out.len(), 3, "after a reconnect everything again");
    }

    #[test]
    fn common_blink_phase() {
        assert!(blink_on(0) && blink_on(299));
        assert!(!blink_on(300) && !blink_on(599));
        assert!(blink_on(600));
    }
}
