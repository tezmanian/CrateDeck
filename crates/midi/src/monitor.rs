//! MIDI monitor: the last 200 incoming messages with what they did, for
//! building mappings and reporting problems. Entries are plain values (no
//! allocation per message once the ring is full). Recordings exported from
//! the monitor can be replayed through a mapping in tests.

use std::collections::VecDeque;

use crate::compiled::Outcome;

/// Entries kept.
pub const CAPACITY: usize = 200;

/// One message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Milliseconds since the monitor started.
    pub t_ms: u64,
    /// Raw bytes (up to 3) and their count.
    pub bytes: [u8; 3],
    /// Number of bytes.
    pub len: u8,
    /// What the message did.
    pub outcome: Outcome,
}

impl Entry {
    /// Message type, channel (1-based), number and value for display.
    pub fn fields(&self) -> (&'static str, u8, u8, u8) {
        let s = self.bytes[0];
        let ch = (s & 0x0F) + 1;
        let kind = match s & 0xF0 {
            0x90 if self.bytes[2] > 0 => "Note On",
            0x90 | 0x80 => "Note Off",
            0xB0 => "CC",
            0xE0 => "Pitch Bend",
            _ => "?",
        };
        (kind, ch, self.bytes[1], self.bytes[2])
    }
}

/// The ring of recent messages.
#[derive(Debug, Clone)]
pub struct Monitor {
    entries: VecDeque<Entry>,
    /// Paused: new messages are not recorded.
    pub paused: bool,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            entries: VecDeque::with_capacity(CAPACITY),
            paused: false,
        }
    }
}

impl Monitor {
    /// Record a message.
    pub fn push(&mut self, t_ms: u64, raw: &[u8], outcome: Outcome) {
        if self.paused {
            return;
        }
        if self.entries.len() == CAPACITY {
            self.entries.pop_front();
        }
        let mut bytes = [0u8; 3];
        let len = raw.len().min(3);
        bytes[..len].copy_from_slice(&raw[..len]);
        self.entries.push_back(Entry {
            t_ms,
            bytes,
            len: len as u8,
            outcome,
        });
    }

    /// Entries, oldest first.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }

    /// Remove everything.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// As a recording (`time_ms hex bytes` per line) for bug reports and
    /// replay tests; `label` names the target of an entry.
    pub fn recording(&self, label: impl Fn(&Entry) -> String) -> String {
        let mut s = String::from("# CrateDeck MIDI recording: time_ms  bytes (hex)  # target\n");
        for e in &self.entries {
            let hex: Vec<String> = e.bytes[..e.len as usize]
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect();
            s.push_str(&format!(
                "{:>8}  {}  # {}\n",
                e.t_ms,
                hex.join(" "),
                label(e)
            ));
        }
        s
    }
}

/// Read a recording (see [`Monitor::recording`]): `(time_ms, bytes)` per
/// message; comments and empty lines are skipped.
pub fn parse_recording(text: &str) -> Vec<(u64, Vec<u8>)> {
    text.lines()
        .filter_map(|l| {
            let l = l.split('#').next()?.trim();
            if l.is_empty() {
                return None;
            }
            let mut it = l.split_whitespace();
            let t = it.next()?.parse().ok()?;
            let bytes: Option<Vec<u8>> = it.map(|h| u8::from_str_radix(h, 16).ok()).collect();
            Some((t, bytes?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_200_and_round_trips_a_recording() {
        let mut m = Monitor::default();
        for i in 0..250u64 {
            m.push(i, &[0x91, (i % 128) as u8, 127], Outcome::Bound(1));
        }
        assert_eq!(m.entries().count(), CAPACITY);
        assert_eq!(m.entries().next().unwrap().t_ms, 50);
        m.paused = true;
        m.push(999, &[0x80, 1, 0], Outcome::Unbound);
        assert_eq!(m.entries().last().unwrap().t_ms, 249);
        let text = m.recording(|_| "deck1.play".into());
        let back = parse_recording(&text);
        assert_eq!(back.len(), CAPACITY);
        assert_eq!(back[0], (50, vec![0x91, 50, 127]));
        let e = m.entries().next().unwrap();
        assert_eq!(e.fields(), ("Note On", 2, 50, 127));
    }
}
