//! Phrases, vocal regions and the small overview of a track: storing the
//! analysis results, hot cues at phrase borders (only empty slots) and the
//! "intro without vocals" check of the search.

use analysis::phrases::{Phrase, PhraseKind};

use crate::{HotCue, Library, Result, Track, TrackId, HOT_CUES};

/// Colour of a phrase kind (bands in the overview, hot cues).
pub fn phrase_color(k: PhraseKind) -> u32 {
    match k {
        PhraseKind::Intro => 0x3A8DDE,
        PhraseKind::Build => 0xE0B030,
        PhraseKind::Main => 0xE04848,
        PhraseKind::Break => 0x8A63D2,
        PhraseKind::Outro => 0x3AAE8A,
    }
}

/// Label of a phrase kind on a hot cue.
pub fn phrase_label(k: PhraseKind) -> &'static str {
    match k {
        PhraseKind::Intro => "Intro",
        PhraseKind::Build => "Build",
        PhraseKind::Main => "Drop",
        PhraseKind::Break => "Break",
        PhraseKind::Outro => "Outro",
    }
}

/// Put hot cues on the phrase borders – only into empty slots, never next
/// to an existing cue (0.5 s). Returns how many were set.
pub fn fill_phrase_cues(t: &mut Track) -> usize {
    let mut n = 0;
    for p in t.phrases.clone() {
        let taken = t
            .hot_cues
            .iter()
            .flatten()
            .any(|h| (h.position - p.start).abs() < 0.5);
        if taken {
            continue;
        }
        let Some(slot) = (0..HOT_CUES).find(|s| t.hot_cues[*s].is_none()) else {
            break;
        };
        t.hot_cues[slot] = Some(HotCue {
            position: p.start,
            color: phrase_color(p.kind),
            label: phrase_label(p.kind).into(),
        });
        n += 1;
    }
    n
}

/// End of the intro: the first phrase if it is an intro, else the first
/// 32 bars (16 beats … at 128 BPM: 60 s) are taken as the intro.
pub fn intro_end(t: &Track) -> f64 {
    match t.phrases.first() {
        Some(p) if p.kind == PhraseKind::Intro => p.end,
        _ if t.bpm > 0.0 => t.grid_offset + 32.0 * 4.0 * 60.0 / t.bpm,
        _ => 60.0,
    }
}

/// `vocals:` search: `none` = no vocals at all, `intro` = the intro has no
/// vocals, `yes` = vocals somewhere. Tracks without vocal data (no stems)
/// never match.
pub fn vocals_match(t: &Track, what: &str) -> bool {
    let Some(v) = &t.vocals else {
        return false;
    };
    match what {
        "none" | "no" | "0" => v.is_empty(),
        "intro" => !analysis::vocals::any_in(v, 0.0, intro_end(t)),
        "yes" | "1" => !v.is_empty(),
        _ => false,
    }
}

impl Library {
    /// Store phrases and the overview from the analysis; with `cues`, set
    /// hot cues on the phrase borders (empty slots only). Mix points that
    /// were not set by hand follow the phrases.
    pub fn set_phrases(
        &mut self,
        id: TrackId,
        phrases: Vec<Phrase>,
        overview: Vec<u8>,
        cues: bool,
        mix_beats: u32,
    ) -> Result<usize> {
        let mut set = 0;
        self.update(id, |t| {
            t.phrases = phrases;
            if !overview.is_empty() {
                t.overview = overview;
            }
            if cues {
                set = fill_phrase_cues(t);
            }
            t.refresh_mix_points(mix_beats);
        })?;
        Ok(set)
    }

    /// Store the vocal regions of a track (from its vocal stem).
    pub fn set_vocals(&mut self, id: TrackId, regions: Vec<(f64, f64)>) -> Result<()> {
        self.update(id, |t| t.vocals = Some(regions))
    }

    /// Tracks with stems whose vocal regions are not known yet.
    pub fn vocals_missing(&self) -> Vec<TrackId> {
        self.tracks()
            .iter()
            .filter(|t| t.stems_cached && t.vocals.is_none())
            .map(|t| t.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phr(a: f64, b: f64, kind: PhraseKind) -> Phrase {
        Phrase {
            start: a,
            end: b,
            kind,
        }
    }

    fn track() -> Track {
        Track {
            path: "/a.mp3".into(),
            bpm: 120.0,
            duration: 300.0,
            phrases: vec![
                phr(0.0, 64.0, PhraseKind::Intro),
                phr(64.0, 192.0, PhraseKind::Main),
                phr(192.0, 256.0, PhraseKind::Break),
                phr(256.0, 300.0, PhraseKind::Outro),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn phrase_cues_only_fill_empty_slots() {
        let mut t = track();
        t.hot_cues[0] = Some(HotCue {
            position: 10.0,
            color: 1,
            label: "mine".into(),
        });
        t.hot_cues[1] = Some(HotCue {
            position: 64.2,
            color: 2,
            label: String::new(),
        });
        assert_eq!(fill_phrase_cues(&mut t), 3, "64 s already has a cue");
        assert_eq!(
            t.hot_cues[0].as_ref().unwrap().label,
            "mine",
            "never overwritten"
        );
        assert_eq!(t.hot_cues[1].as_ref().unwrap().position, 64.2);
        let set: Vec<(f64, String)> = t.hot_cues[2..5]
            .iter()
            .map(|h| {
                let h = h.as_ref().unwrap();
                (h.position, h.label.clone())
            })
            .collect();
        assert_eq!(
            set,
            vec![
                (0.0, "Intro".into()),
                (192.0, "Break".into()),
                (256.0, "Outro".into())
            ]
        );
        // Again: nothing new.
        assert_eq!(fill_phrase_cues(&mut t), 0);
        // All slots full: nothing is set.
        let mut full = track();
        for (k, h) in full.hot_cues.iter_mut().enumerate() {
            *h = Some(HotCue {
                position: 500.0 + k as f64,
                color: 0,
                label: String::new(),
            });
        }
        assert_eq!(fill_phrase_cues(&mut full), 0);
    }

    #[test]
    fn mix_points_follow_the_phrases_unless_set_by_hand() {
        let mut t = track();
        t.audible = Some((0.0, 300.0));
        assert_eq!(t.mix_points(32), (64.0, 256.0));
        t.mix_in_manual = true;
        t.mix_in = Some(12.0);
        assert_eq!(t.mix_points(32).0, 12.0);
    }

    #[test]
    fn vocals_search() {
        let mut t = track();
        assert!(!vocals_match(&t, "none"), "unknown without stems");
        t.vocals = Some(vec![]);
        assert!(vocals_match(&t, "none") && vocals_match(&t, "intro"));
        t.vocals = Some(vec![(70.0, 120.0)]);
        assert!(!vocals_match(&t, "none"));
        assert!(vocals_match(&t, "intro"), "vocals start after the intro");
        assert!(vocals_match(&t, "yes"));
        t.vocals = Some(vec![(30.0, 40.0)]);
        assert!(!vocals_match(&t, "intro"));
    }

    #[test]
    fn stored_and_loaded_again() {
        let dir = std::env::temp_dir().join(format!("cratedeck_extras_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = dir.join("library.sqlite");
        let id;
        {
            let mut lib = Library::open(&db).unwrap();
            id = lib.add_scanned(vec![track()]).unwrap()[0];
            let p = track().phrases;
            assert_eq!(lib.set_phrases(id, p, vec![1, 2, 3], true, 32).unwrap(), 4);
            lib.set_vocals(id, vec![(70.0, 120.0), (200.0, 230.5)])
                .unwrap();
            let other = lib
                .add_scanned(vec![Track {
                    path: "/b.mp3".into(),
                    ..Default::default()
                }])
                .unwrap()[0];
            lib.set_vocals(other, vec![]).unwrap();
            lib.flush();
        }
        let lib = Library::open(&db).unwrap();
        let t = lib.get(id).unwrap();
        assert_eq!(t.phrases, track().phrases);
        assert_eq!(t.overview, vec![1, 2, 3]);
        assert_eq!(t.vocals, Some(vec![(70.0, 120.0), (200.0, 230.5)]));
        assert_eq!(t.hot_cues.iter().flatten().count(), 4);
        assert_eq!(t.mix_in, Some(64.0));
        assert!(
            lib.tracks().iter().any(|x| x.vocals == Some(vec![])),
            "known: no vocals"
        );
        drop(lib);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
