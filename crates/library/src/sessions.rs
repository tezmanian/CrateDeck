//! The play history in sessions: a new session starts after a pause of
//! two hours or where the user started one by hand.

use crate::store::WriteOp;
use crate::{HistoryEntry, Library, ListKind, Result};

/// Pause after which a new session starts (ms).
pub const GAP_MS: u64 = 2 * 3600 * 1000;

/// One session of the play history.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    /// First play (ms).
    pub start_ms: u64,
    /// Last play (ms).
    pub end_ms: u64,
    /// The plays, oldest first.
    pub entries: Vec<HistoryEntry>,
}

/// Group the history (oldest first) into sessions, newest session first.
pub fn sessions(history: &[HistoryEntry], breaks: &[u64], gap_ms: u64) -> Vec<Session> {
    let mut out: Vec<Session> = Vec::new();
    for h in history {
        let new = match out.last() {
            None => true,
            Some(s) => {
                h.played_at_ms.saturating_sub(s.end_ms) > gap_ms
                    || breaks.iter().any(|b| *b > s.end_ms && *b <= h.played_at_ms)
            }
        };
        if new {
            out.push(Session {
                start_ms: h.played_at_ms,
                end_ms: h.played_at_ms,
                entries: vec![*h],
            });
        } else if let Some(s) = out.last_mut() {
            s.end_ms = h.played_at_ms;
            s.entries.push(*h);
        }
    }
    out.reverse();
    out
}

impl Library {
    /// The history in sessions, newest first.
    pub fn sessions(&self) -> Vec<Session> {
        sessions(&self.history, &self.history_breaks, GAP_MS)
    }

    /// The next play starts a new session.
    pub fn start_new_session(&mut self) -> Result<()> {
        let now = crate::now_millis();
        self.history_breaks.push(now);
        self.write(WriteOp::AddHistoryBreak(now));
        self.revision += 1;
        Ok(())
    }

    /// Save a session as a playlist. Returns its id.
    pub fn session_to_playlist(&mut self, start_ms: u64, name: &str) -> Result<Option<u64>> {
        let Some(s) = self.sessions().into_iter().find(|s| s.start_ms == start_ms) else {
            return Ok(None);
        };
        let id = self.create_list(name, ListKind::Playlist)?;
        let ids: Vec<u64> = s.entries.iter().map(|h| h.track).collect();
        self.add_to_list(id, &ids)?;
        Ok(Some(id))
    }

    /// A session as a text track list ("Artist – Title" per line), e.g.
    /// for the description of a mix upload.
    pub fn session_text(&self, start_ms: u64) -> String {
        let Some(s) = self.sessions().into_iter().find(|s| s.start_ms == start_ms) else {
            return String::new();
        };
        s.entries
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let t = self.get(h.track)?;
                Some(format!("{:02}. {}", i + 1, t.display_name()))
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(min: u64, track: u64) -> HistoryEntry {
        HistoryEntry {
            played_at_ms: min * 60_000,
            track,
        }
    }

    #[test]
    fn pauses_and_manual_breaks_split_sessions() {
        let hist = vec![h(0, 1), h(5, 2), h(10, 3), h(200, 4), h(205, 5), h(210, 6)];
        let s = sessions(&hist, &[], GAP_MS);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].entries.len(), 3, "newest first");
        assert_eq!(s[1].start_ms, 0);
        assert_eq!(s[1].end_ms, 10 * 60_000);
        // A manual break at minute 7.
        let s = sessions(&hist, &[7 * 60_000], GAP_MS);
        assert_eq!(s.len(), 3);
        assert_eq!(s[2].entries.len(), 2);
    }

    #[test]
    fn session_as_playlist_and_text() {
        let mut lib = Library::in_memory();
        let ids = lib
            .add_scanned(vec![
                crate::Track {
                    path: "/a.mp3".into(),
                    title: "One".into(),
                    artist: "A".into(),
                    ..Default::default()
                },
                crate::Track {
                    path: "/b.mp3".into(),
                    title: "Two".into(),
                    ..Default::default()
                },
            ])
            .unwrap();
        lib.import_history(&[h(1, ids[0]), h(4, ids[1]), h(9, ids[0])]);
        let s = lib.sessions();
        assert_eq!(s.len(), 1);
        let p = lib
            .session_to_playlist(s[0].start_ms, "Gig")
            .unwrap()
            .unwrap();
        assert_eq!(lib.list(p).unwrap().tracks, vec![ids[0], ids[1], ids[0]]);
        assert_eq!(
            lib.session_text(s[0].start_ms),
            "01. A – One\n02. Two\n03. A – One\n"
        );
        assert_eq!(
            lib.source_ids(crate::Source::Session(s[0].start_ms)),
            vec![ids[0], ids[1], ids[0]]
        );
    }
}
