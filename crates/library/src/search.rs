//! Search syntax: full text plus field filters.
//!
//! ```text
//! sunrise                 full text (title, artist, album, genre, key, BPM, comment, file)
//! "deep house"            full text with a space
//! bpm:120-128             range (also bpm:>=124, bpm:<100, bpm:128 = 127.5–128.5)
//! key:8A                  exact key; key:8A~ = harmonically compatible
//! genre:house             text in a field (title, artist, album, genre, comment, file)
//! rating:>=4  year:2020-2024  played:0  duration:>300
//! added:<30d              added in the last 30 days (h, d, w, m, y); added:>1y older
//! lastplayed:>90d         not played for 90 days (or never)
//! stems:ki  stems:dsp  stems:yes  stems:no
//! vocals:intro  vocals:none  vocals:yes   (from the vocal stem; needs stems)
//! missing:yes  offline:yes   (file missing / drive not connected)
//! -artist:xyz  -remix     a leading minus excludes
//! ```
//!
//! [`parse`] never fails: an unknown field or a bad value becomes a warning
//! (shown to the user) and the term is ignored.

use std::collections::HashSet;

use crate::{Track, TrackId};

/// Text fields a filter can look into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextField {
    /// Title.
    Title,
    /// Artist.
    Artist,
    /// Album.
    Album,
    /// Genre.
    Genre,
    /// Comment.
    Comment,
    /// File path.
    File,
}

/// Number range (inclusive).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    /// Lower bound.
    pub min: f64,
    /// Upper bound.
    pub max: f64,
}

impl Range {
    fn contains(&self, v: f64) -> bool {
        v >= self.min && v <= self.max
    }
}

/// Which stems a track should have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StemsWant {
    /// Any precomputed stems.
    Any,
    /// AI stems.
    Ai,
    /// DSP stems.
    Dsp,
    /// None.
    None,
}

/// One condition.
#[derive(Debug, Clone, PartialEq)]
pub enum Cond {
    /// Full text (lower case).
    Text(String),
    /// Text in a field (lower case).
    Field(TextField, String),
    /// Tempo.
    Bpm(Range),
    /// Release year.
    Year(Range),
    /// Rating 0..5.
    Rating(Range),
    /// Play count.
    Played(Range),
    /// Duration in seconds.
    Duration(Range),
    /// Key (Camelot), `compatible` = harmonically compatible.
    Key {
        /// Camelot key.
        key: String,
        /// Also compatible keys.
        compatible: bool,
    },
    /// Added within (`newer`) or before the last `secs` seconds.
    Added {
        /// Age in seconds.
        secs: u64,
        /// Newer than that (else older).
        newer: bool,
    },
    /// Last played within / before the last `secs` (never played = older).
    LastPlayed {
        /// Age in seconds.
        secs: u64,
        /// Newer than that (else older).
        newer: bool,
    },
    /// Stems.
    Stems(StemsWant),
    /// File missing.
    Missing(bool),
    /// On a drive that is not connected.
    Offline(bool),
    /// Vocal regions: "intro" (intro without vocals), "none", "yes".
    Vocals(&'static str),
}

/// A term: a condition, maybe negated.
#[derive(Debug, Clone, PartialEq)]
pub struct Term {
    /// Exclude instead of include.
    pub negate: bool,
    /// The condition.
    pub cond: Cond,
}

/// A parsed search.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    /// All must match.
    pub terms: Vec<Term>,
    /// Problems found while parsing (unknown field, bad value).
    pub warnings: Vec<String>,
}

/// What the matching needs besides the track.
#[derive(Debug, Clone, Copy, Default)]
pub struct MatchCtx<'a> {
    /// Unix time now.
    pub now_secs: u64,
    /// Tracks whose file is missing.
    pub missing: Option<&'a HashSet<TrackId>>,
    /// Tracks on drives that are not connected.
    pub offline: Option<&'a HashSet<TrackId>>,
}

/// Split into words; quotes group words (`genre:"deep house"`).
fn tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn num(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse().ok()
}

/// `120-128`, `>=4`, `<4`, `=3`, `128` (with `exact_width` around a single
/// value, e.g. ±0.5 for BPM).
fn range(v: &str, exact_width: f64) -> Option<Range> {
    let v = v.trim();
    let big = f64::MAX;
    if let Some(r) = v.strip_prefix(">=") {
        return num(r).map(|x| Range { min: x, max: big });
    }
    if let Some(r) = v.strip_prefix("<=") {
        return num(r).map(|x| Range { min: -big, max: x });
    }
    if let Some(r) = v.strip_prefix('>') {
        return num(r).map(|x| Range {
            min: x + 1e-9,
            max: big,
        });
    }
    if let Some(r) = v.strip_prefix('<') {
        return num(r).map(|x| Range {
            min: -big,
            max: x - 1e-9,
        });
    }
    let v = v.strip_prefix('=').unwrap_or(v);
    if let Some((a, b)) = v.split_once('-').filter(|(a, _)| !a.is_empty()) {
        let (a, b) = (num(a)?, num(b)?);
        return Some(Range {
            min: a.min(b),
            max: a.max(b),
        });
    }
    num(v).map(|x| Range {
        min: x - exact_width,
        max: x + exact_width,
    })
}

/// `<30d` (newer) / `>1y` (older) → (seconds, newer).
fn age(v: &str) -> Option<(u64, bool)> {
    let (newer, rest) = if let Some(r) = v.strip_prefix('<') {
        (true, r)
    } else if let Some(r) = v.strip_prefix('>') {
        (false, r)
    } else {
        (true, v)
    };
    let rest = rest.trim_start_matches('=');
    let unit = rest.chars().last()?;
    let mult = match unit.to_ascii_lowercase() {
        'h' => 3_600,
        'd' | 't' => 86_400,
        'w' => 7 * 86_400,
        'm' => 30 * 86_400,
        'y' | 'j' => 365 * 86_400,
        _ => return None,
    };
    let n: f64 = num(&rest[..rest.len() - unit.len_utf8()])?;
    Some(((n * mult as f64) as u64, newer))
}

fn yes_no(v: &str) -> Option<bool> {
    match v.to_lowercase().as_str() {
        "yes" | "ja" | "true" | "1" | "y" | "j" => Some(true),
        "no" | "nein" | "false" | "0" | "n" => Some(false),
        _ => None,
    }
}

/// Parse a search text.
pub fn parse(text: &str) -> Query {
    let mut q = Query::default();
    for tok in tokens(text) {
        let (negate, body) = match tok.strip_prefix('-') {
            Some(b) if !b.is_empty() => (true, b.to_string()),
            _ => (false, tok.clone()),
        };
        let Some((field, value)) = body.split_once(':').filter(|(f, _)| !f.is_empty()) else {
            q.terms.push(Term {
                negate,
                cond: Cond::Text(body.to_lowercase()),
            });
            continue;
        };
        let field_l = field.to_lowercase();
        let value_l = value.to_lowercase();
        let text = |f: TextField| Some(Cond::Field(f, value_l.clone()));
        let cond = match field_l.as_str() {
            "title" | "titel" => text(TextField::Title),
            "artist" | "künstler" | "kuenstler" => text(TextField::Artist),
            "album" => text(TextField::Album),
            "genre" => text(TextField::Genre),
            "comment" | "kommentar" => text(TextField::Comment),
            "file" | "datei" | "path" | "pfad" => text(TextField::File),
            "bpm" => range(value, 0.5).map(Cond::Bpm),
            "year" | "jahr" => range(value, 0.0).map(Cond::Year),
            "rating" | "bewertung" | "stars" | "sterne" => range(value, 0.0).map(Cond::Rating),
            "played" | "gespielt" | "plays" => range(value, 0.0).map(Cond::Played),
            "duration" | "länge" | "laenge" | "length" => range(value, 0.5).map(Cond::Duration),
            "key" | "tonart" => {
                let compatible = value.ends_with('~');
                let k = value.trim_end_matches('~');
                analysis::MusicalKey::parse(k).map(|k| Cond::Key {
                    key: k.camelot_string(),
                    compatible,
                })
            }
            "added" | "hinzugefügt" | "hinzugefuegt" | "neu" => {
                age(&value_l).map(|(secs, newer)| Cond::Added { secs, newer })
            }
            "lastplayed" | "zuletzt" => {
                age(&value_l).map(|(secs, newer)| Cond::LastPlayed { secs, newer })
            }
            "stems" => match value_l.as_str() {
                "ki" | "ai" => Some(Cond::Stems(StemsWant::Ai)),
                "dsp" => Some(Cond::Stems(StemsWant::Dsp)),
                v => {
                    yes_no(v).map(|b| Cond::Stems(if b { StemsWant::Any } else { StemsWant::None }))
                }
            },
            "missing" | "fehlt" => yes_no(&value_l).map(Cond::Missing),
            "offline" => yes_no(&value_l).map(Cond::Offline),
            "vocals" | "gesang" => match value_l.as_str() {
                "intro" => Some(Cond::Vocals("intro")),
                "none" | "no" | "nein" | "kein" => Some(Cond::Vocals("none")),
                "yes" | "ja" => Some(Cond::Vocals("yes")),
                _ => None,
            },
            _ => {
                q.warnings.push(format!("unknown field “{field}”"));
                continue;
            }
        };
        match cond {
            Some(cond) => q.terms.push(Term { negate, cond }),
            None => q
                .warnings
                .push(format!("bad value “{value}” for “{field}”")),
        }
    }
    q
}

fn field_text(t: &Track, f: TextField) -> String {
    match f {
        TextField::Title => t.title.to_lowercase(),
        TextField::Artist => t.artist.to_lowercase(),
        TextField::Album => t.album.to_lowercase(),
        TextField::Genre => t.genre.to_lowercase(),
        TextField::Comment => t.comment.to_lowercase(),
        TextField::File => t.path.to_string_lossy().to_lowercase(),
    }
}

impl Cond {
    /// Does a track meet the condition?
    pub fn matches(&self, t: &Track, ctx: &MatchCtx) -> bool {
        let older_than = |time: Option<u64>, secs: u64, newer: bool| {
            let limit = ctx.now_secs.saturating_sub(secs);
            match time {
                Some(v) if newer => v >= limit,
                Some(v) => v < limit,
                None => !newer,
            }
        };
        match self {
            Cond::Text(s) => t.search_text.contains(s.as_str()),
            Cond::Field(f, s) => field_text(t, *f).contains(s.as_str()),
            Cond::Bpm(r) => t.bpm > 0.0 && r.contains(t.bpm),
            Cond::Year(r) => t.year > 0 && r.contains(t.year as f64),
            Cond::Rating(r) => r.contains(t.rating as f64),
            Cond::Played(r) => r.contains(t.play_count as f64),
            Cond::Duration(r) => r.contains(t.duration),
            Cond::Key { key, compatible } => {
                if !compatible {
                    return t.key.eq_ignore_ascii_case(key);
                }
                use analysis::key::Compatibility;
                match (
                    analysis::MusicalKey::parse(key),
                    analysis::MusicalKey::parse(&t.key),
                ) {
                    (Some(a), Some(b)) => matches!(
                        a.compatibility(&b),
                        Compatibility::Perfect | Compatibility::Compatible
                    ),
                    _ => false,
                }
            }
            Cond::Added { secs, newer } => older_than(Some(t.added), *secs, *newer),
            Cond::LastPlayed { secs, newer } => older_than(t.last_played, *secs, *newer),
            Cond::Vocals(w) => crate::extras::vocals_match(t, w),
            Cond::Stems(w) => match w {
                StemsWant::Any => t.stems_cached,
                StemsWant::None => !t.stems_cached,
                StemsWant::Ai => t.stems_cached && t.stems_source.starts_with("KI"),
                StemsWant::Dsp => t.stems_cached && !t.stems_source.starts_with("KI"),
            },
            Cond::Missing(b) => ctx.missing.is_some_and(|m| m.contains(&t.id)) == *b,
            Cond::Offline(b) => ctx.offline.is_some_and(|m| m.contains(&t.id)) == *b,
        }
    }
}

impl Term {
    /// Does a track meet the term?
    pub fn matches(&self, t: &Track, ctx: &MatchCtx) -> bool {
        self.cond.matches(t, ctx) != self.negate
    }
}

impl Query {
    /// All terms match (an empty query matches everything).
    pub fn matches(&self, t: &Track, ctx: &MatchCtx) -> bool {
        self.terms.iter().all(|x| x.matches(t, ctx))
    }

    /// Any term matches (smart playlists with "any rule").
    pub fn matches_any(&self, t: &Track, ctx: &MatchCtx) -> bool {
        self.terms.is_empty() || self.terms.iter().any(|x| x.matches(t, ctx))
    }

    /// Nothing to filter.
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t() -> Track {
        let mut t = Track {
            id: 1,
            path: "/music/House/Artist X - Deep One (Original Mix).mp3".into(),
            title: "Deep One".into(),
            artist: "Artist X".into(),
            album: "Summer".into(),
            genre: "Deep House".into(),
            bpm: 124.0,
            key: "8A".into(),
            rating: 4,
            play_count: 0,
            added: 1_000_000,
            year: 2021,
            duration: 360.0,
            ..Default::default()
        };
        t.update_search_text();
        t
    }

    fn m(q: &str) -> bool {
        let ctx = MatchCtx {
            now_secs: 1_000_000 + 10 * 86_400,
            ..Default::default()
        };
        let q = parse(q);
        assert!(q.warnings.is_empty(), "{:?}", q.warnings);
        q.matches(&t(), &ctx)
    }

    #[test]
    fn filters() {
        assert!(m("deep"));
        assert!(m("bpm:120-128") && m("bpm:124") && m("bpm:>=124") && !m("bpm:>124"));
        assert!(m("bpm:128-120"), "reversed range");
        assert!(m("key:8A") && m("key:am") && !m("key:9A") && m("key:9A~") && m("key:8B~"));
        assert!(!m("key:3A~"));
        assert!(m("genre:house") && m("genre:\"deep house\"") && !m("genre:techno"));
        assert!(m("rating:>=4") && !m("rating:5") && m("played:0") && !m("played:>0"));
        assert!(m("added:<30d") && !m("added:<1w") && m("added:>1w"));
        assert!(m("lastplayed:>90d"), "never played counts as long ago");
        assert!(m("year:2020-2024") && m("jahr:2021") && m("duration:>300"));
        assert!(m("stems:no") && !m("stems:ki"));
        assert!(
            !m("vocals:none") && !m("vocals:intro"),
            "no stems: no vocal data"
        );
        assert!(parse("vocals:maybe").warnings.len() == 1);
        assert!(m("file:original") && m("titel:deep") && m("artist:x"));
    }

    #[test]
    fn combinations_and_exclusion() {
        assert!(m("genre:house bpm:120-128 rating:>=3"));
        assert!(!m("genre:house bpm:130-140"));
        assert!(!m("-artist:\"artist x\""));
        assert!(m("-artist:xyz deep"));
        assert!(!m("deep -summer"), "excluded word in the album");
        assert!(m("- deep"), "a lone minus is just a word");
    }

    #[test]
    fn unknown_fields_and_bad_values_are_warnings() {
        let q = parse("color:red bpm:fast deep");
        assert_eq!(q.warnings.len(), 2);
        assert_eq!(q.terms.len(), 1, "the rest still works");
        let ctx = MatchCtx::default();
        assert!(q.matches(&t(), &ctx));
    }

    #[test]
    fn missing_and_offline_use_the_context() {
        let mut set = HashSet::new();
        set.insert(1);
        let ctx = MatchCtx {
            missing: Some(&set),
            ..Default::default()
        };
        assert!(parse("missing:yes").matches(&t(), &ctx));
        assert!(!parse("missing:no").matches(&t(), &ctx));
        assert!(parse("offline:no").matches(&t(), &ctx));
        assert!(parse("bpm:1-2 deep").matches_any(&t(), &ctx));
    }
}

#[cfg(test)]
mod speed {
    use super::*;
    use crate::{Library, SortColumn, Source};

    #[test]
    fn fifty_thousand_tracks_filter_and_sort_quickly() {
        let mut lib = Library::in_memory();
        let tracks: Vec<Track> = (0..50_000u64)
            .map(|i| Track {
                path: format!("/m/{i}.mp3").into(),
                title: format!("Track {i}"),
                artist: format!("Artist {}", i % 997),
                genre: if i % 3 == 0 {
                    "House".into()
                } else {
                    "Techno".into()
                },
                bpm: 110.0 + (i % 40) as f64,
                key: "8A".into(),
                rating: (i % 6) as u8,
                ..Default::default()
            })
            .collect();
        lib.add_scanned(tracks).unwrap();
        let start = std::time::Instant::now();
        let q = parse("genre:house bpm:120-128 rating:>=3 -artist:\"artist 5\"");
        let ctx = MatchCtx::default();
        let r = lib.query_parsed(Source::Collection, &q, &ctx, SortColumn::Bpm, true);
        let el = start.elapsed();
        eprintln!("filter + sort of 50 000 tracks: {el:?} ({} hits)", r.len());
        assert!(!r.is_empty());
        // Generous for slow CI machines; a refresh only runs when the view changes.
        assert!(el.as_millis() < 500, "{el:?}");
    }
}
