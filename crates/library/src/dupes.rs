//! Finding and merging duplicates: same title and artist (normalised,
//! without "(Original Mix)" and the like), duration within 2 s, and
//! optionally a light fingerprint (loudness within 1 LU).

use std::collections::HashMap;

use crate::store::WriteOp;
use crate::{Library, ListKind, Result, Track, TrackId, HOT_CUES};

/// Version words that make no different track.
const GENERIC: [&str; 12] = [
    "original mix",
    "extended mix",
    "extended version",
    "radio edit",
    "radio mix",
    "club mix",
    "original version",
    "album version",
    "remastered",
    "remaster",
    "explicit",
    "clean",
];

/// Normalise a title or artist for comparing.
pub fn normalize(s: &str) -> String {
    let mut t = s.to_lowercase();
    // Bracketed generic version tags go; real remixes stay.
    for (open, close) in [('(', ')'), ('[', ']')] {
        let mut out = String::new();
        let mut rest = t.as_str();
        while let Some(i) = rest.find(open) {
            let (before, after) = rest.split_at(i);
            out.push_str(before);
            match after.find(close) {
                Some(j) => {
                    let inner = &after[1..j];
                    let generic = GENERIC.contains(&inner.trim()) || inner.contains("remaster");
                    if !generic {
                        out.push(' ');
                        out.push_str(inner);
                    }
                    rest = &after[j + 1..];
                }
                None => {
                    rest = after;
                    break;
                }
            }
        }
        out.push_str(rest);
        t = out;
    }
    // "feat." parts.
    for f in [" feat. ", " feat ", " ft. ", " featuring "] {
        if let Some(i) = t.find(f) {
            t.truncate(i);
        }
    }
    t.chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Groups of duplicates (each at least two tracks, in library order).
pub fn find_duplicates(tracks: &[Track], fingerprint: bool) -> Vec<Vec<TrackId>> {
    let mut by_name: HashMap<(String, String), Vec<&Track>> = HashMap::new();
    for t in tracks {
        let title = normalize(&t.title);
        if title.is_empty() {
            continue;
        }
        by_name
            .entry((normalize(&t.artist), title))
            .or_default()
            .push(t);
    }
    let mut out = Vec::new();
    for (_, mut v) in by_name {
        if v.len() < 2 {
            continue;
        }
        v.sort_by_key(|t| t.id);
        // Split by duration (±2 s) and the loudness fingerprint.
        let mut groups: Vec<Vec<&Track>> = Vec::new();
        for t in v {
            let fits = |g: &Vec<&Track>| {
                let o = g[0];
                let dur = o.duration <= 0.0
                    || t.duration <= 0.0
                    || (o.duration - t.duration).abs() <= 2.0;
                let loud = !fingerprint
                    || match (o.loudness, t.loudness) {
                        (Some(a), Some(b)) => (a - b).abs() <= 1.0,
                        _ => true,
                    };
                dur && loud
            };
            match groups.iter_mut().find(|g| fits(g)) {
                Some(g) => g.push(t),
                None => groups.push(vec![t]),
            }
        }
        out.extend(
            groups
                .into_iter()
                .filter(|g| g.len() > 1)
                .map(|g| g.iter().map(|t| t.id).collect::<Vec<_>>()),
        );
    }
    out.sort();
    out
}

impl Library {
    /// Keep `keep`, remove `others`: their list entries point to `keep`,
    /// their hot cues fill its empty slots, the best rating, the play counts
    /// and the latest play are taken over.
    pub fn merge_duplicates(&mut self, keep: TrackId, others: &[TrackId]) -> Result<()> {
        let others: Vec<TrackId> = others.iter().copied().filter(|o| *o != keep).collect();
        let old: Vec<Track> = others
            .iter()
            .filter_map(|o| self.get(*o).cloned())
            .collect();
        self.update(keep, |k| {
            for o in &old {
                for slot in 0..HOT_CUES {
                    if k.hot_cues[slot].is_none() {
                        k.hot_cues[slot] = o.hot_cues[slot].clone();
                    }
                }
                if k.cue_point == 0.0 {
                    k.cue_point = o.cue_point;
                }
                k.rating = k.rating.max(o.rating);
                k.play_count += o.play_count;
                k.last_played = k.last_played.max(o.last_played);
                if k.color.is_none() {
                    k.color = o.color;
                }
                if k.comment.is_empty() {
                    k.comment = o.comment.clone();
                }
            }
        })?;
        let mut changed = Vec::new();
        for l in &mut self.lists {
            let before = l.tracks.clone();
            for t in l.tracks.iter_mut() {
                if others.contains(t) {
                    *t = keep;
                }
            }
            if l.kind == ListKind::Crate {
                let mut seen = std::collections::HashSet::new();
                l.tracks.retain(|t| seen.insert(*t));
            }
            if l.tracks != before {
                changed.push(l.clone());
            }
        }
        for l in changed {
            self.write(WriteOp::PutList(l));
        }
        self.remove(&others)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HotCue, HOT_CUE_COLORS};

    #[test]
    fn titles_are_normalised() {
        assert_eq!(normalize("Sunrise (Original Mix)"), "sunrise");
        assert_eq!(normalize("Sunrise [Extended Mix]"), "sunrise");
        assert_eq!(normalize("Sunrise (Bob Remix)"), "sunrise bob remix");
        assert_eq!(normalize("Sun-Rise!  feat. X"), "sun rise");
    }

    fn t(title: &str, dur: f64) -> Track {
        Track {
            path: format!("/m/{title}{dur}.mp3").into(),
            title: title.into(),
            artist: "A".into(),
            duration: dur,
            ..Default::default()
        }
    }

    #[test]
    fn groups_and_merge_keeps_everything() {
        let mut lib = Library::in_memory();
        let ids = lib
            .add_scanned(vec![
                t("Sunrise (Original Mix)", 300.0),
                t("Sunrise", 301.5),
                t("Sunrise (Bob Remix)", 300.0),
                t("Sunrise", 340.0),
                t("Other", 300.0),
            ])
            .unwrap();
        let groups = find_duplicates(lib.tracks(), false);
        assert_eq!(groups, vec![vec![ids[0], ids[1]]]);
        // Data on the copy that goes.
        lib.set_cues(
            ids[1],
            0.0,
            [None, Some(12.0), None, None, None, None, None, None],
        )
        .unwrap();
        lib.set_cues(
            ids[0],
            1.0,
            [Some(4.0), None, None, None, None, None, None, None],
        )
        .unwrap();
        lib.update(ids[1], |x| {
            x.rating = 5;
            x.play_count = 3;
        })
        .unwrap();
        let p = lib.create_list("Set", ListKind::Playlist).unwrap();
        lib.add_to_list(p, &[ids[1], ids[4], ids[1]]).unwrap();
        let c = lib.create_list("Crate", ListKind::Crate).unwrap();
        lib.add_to_list(c, &[ids[0], ids[1]]).unwrap();
        lib.merge_duplicates(ids[0], &[ids[1]]).unwrap();
        assert!(lib.get(ids[1]).is_none());
        let k = lib.get(ids[0]).unwrap();
        assert_eq!(k.rating, 5);
        assert_eq!(k.play_count, 3);
        assert_eq!(
            k.hot_cues[0].as_ref().unwrap().position,
            4.0,
            "own cue stays"
        );
        assert_eq!(
            k.hot_cues[1],
            Some(HotCue {
                position: 12.0,
                color: HOT_CUE_COLORS[1],
                label: String::new()
            }),
            "taken over"
        );
        assert_eq!(lib.list(p).unwrap().tracks, vec![ids[0], ids[4], ids[0]]);
        assert_eq!(lib.list(c).unwrap().tracks, vec![ids[0]]);
    }
}
