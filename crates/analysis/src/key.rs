//! Musical key detection and Camelot notation.
//!
//! A chromagram (energy per pitch class) is accumulated from an STFT of the
//! whole track (55 Hz – 2 kHz, each frame normalised so loud passages don't
//! dominate). The chroma vector is then correlated with the 24 rotated
//! Krumhansl–Kessler major/minor key profiles; the best Pearson correlation
//! wins.

use realfft::RealFftPlanner;
use serde::{Deserialize, Serialize};

const NOTE_NAMES: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];

/// Krumhansl–Kessler probe-tone profiles (index 0 = tonic).
const MAJOR_PROFILE: [f32; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR_PROFILE: [f32; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// A musical key: tonic pitch class (0 = C … 11 = B) and mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MusicalKey {
    /// Pitch class of the tonic, 0 = C.
    pub tonic: u8,
    /// `true` for minor keys.
    pub minor: bool,
}

impl MusicalKey {
    /// Create a key, wrapping the tonic into 0..12.
    pub fn new(tonic: u8, minor: bool) -> Self {
        Self {
            tonic: tonic % 12,
            minor,
        }
    }

    /// Camelot wheel number (1..=12) and letter (`'A'` minor, `'B'` major).
    pub fn camelot(&self) -> (u8, char) {
        // The Camelot number of a major key with tonic t is ((7t + 7) mod 12) + 1;
        // a minor key shares the number of its relative major (tonic + 3).
        let major_tonic = if self.minor {
            (self.tonic + 3) % 12
        } else {
            self.tonic
        };
        let num = ((major_tonic as u32 * 7 + 7) % 12) as u8 + 1;
        (num, if self.minor { 'A' } else { 'B' })
    }

    /// Camelot code such as `"8A"`.
    pub fn camelot_string(&self) -> String {
        let (n, l) = self.camelot();
        format!("{n}{l}")
    }

    /// Classic notation such as `"Am"` or `"F#"`.
    pub fn name(&self) -> String {
        let n = NOTE_NAMES[self.tonic as usize % 12];
        if self.minor {
            format!("{n}m")
        } else {
            n.to_string()
        }
    }

    /// Parse a Camelot code (`"8A"`), an Open-Key-less classic name (`"Am"`,
    /// `"F#m"`, `"Bbmaj"`, `"C# minor"`).
    pub fn parse(s: &str) -> Option<Self> {
        let t = s.trim();
        if t.is_empty() {
            return None;
        }
        // Camelot
        let upper = t.to_ascii_uppercase();
        if let Some(letter) = upper.chars().last() {
            if letter == 'A' || letter == 'B' {
                if let Ok(num) = upper[..upper.len() - 1].parse::<u8>() {
                    if (1..=12).contains(&num) {
                        return Some(Self::from_camelot(num, letter == 'A'));
                    }
                }
            }
        }
        // Classic notation
        let mut chars = t.chars();
        let root = chars.next()?.to_ascii_uppercase();
        let mut pc: i32 = match root {
            'C' => 0,
            'D' => 2,
            'E' => 4,
            'F' => 5,
            'G' => 7,
            'A' => 9,
            'B' => 11,
            _ => return None,
        };
        let rest: String = chars.collect();
        let mut rest = rest.as_str();
        if let Some(r) = rest.strip_prefix('#').or_else(|| rest.strip_prefix('♯')) {
            pc += 1;
            rest = r;
        } else if let Some(r) = rest.strip_prefix('b').or_else(|| rest.strip_prefix('♭')) {
            pc -= 1;
            rest = r;
        }
        let rest = rest.trim().to_ascii_lowercase();
        let minor = rest.starts_with('m') && !rest.starts_with("maj") || rest.starts_with("min");
        Some(Self::new(pc.rem_euclid(12) as u8, minor))
    }

    /// Build a key from a Camelot number (1..=12) and mode.
    pub fn from_camelot(num: u8, minor: bool) -> Self {
        let n = (num.clamp(1, 12) - 1) as u32;
        // invert num = (7t + 7) mod 12 → t = 7·(num − 7) mod 12 (7 is its own inverse mod 12)
        let major_tonic = ((n + 12 - 7) * 7 % 12) as u8;
        if minor {
            Self::new((major_tonic + 9) % 12, true)
        } else {
            Self::new(major_tonic, false)
        }
    }

    /// Harmonic compatibility according to the Camelot wheel.
    pub fn compatibility(&self, other: &MusicalKey) -> Compatibility {
        let (a, la) = self.camelot();
        let (b, lb) = other.camelot();
        let dist = ((a as i32 - b as i32).rem_euclid(12)).min((b as i32 - a as i32).rem_euclid(12));
        if a == b && la == lb {
            Compatibility::Perfect
        } else if (dist == 1 && la == lb) || (dist == 0 && la != lb) {
            Compatibility::Compatible
        } else if dist == 2 && la == lb {
            Compatibility::Energy
        } else {
            Compatibility::Clash
        }
    }
}

impl MusicalKey {
    /// The key moved by whole semitones (mode unchanged; ±12 = same key).
    pub fn transposed(&self, semitones: i32) -> MusicalKey {
        MusicalKey::new(
            (self.tonic as i32 + semitones).rem_euclid(12) as u8,
            self.minor,
        )
    }

    /// Long name such as "B-Moll" / "B minor".
    pub fn long_name(&self, german: bool) -> String {
        const DE: [&str; 12] = [
            "C", "Des", "D", "Es", "E", "F", "Fis", "G", "As", "A", "B", "H",
        ];
        const EN: [&str; 12] = [
            "C", "D♭", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B",
        ];
        let t = self.tonic as usize % 12;
        match (german, self.minor) {
            (true, true) => format!("{}-Moll", DE[t].to_lowercase()),
            (true, false) => format!("{}-Dur", DE[t]),
            (false, true) => format!("{} minor", EN[t]),
            (false, false) => format!("{} major", EN[t]),
        }
    }
}

/// Semitones a playback rate moves the pitch when keylock is off
/// (`12·log2(rate)`); 0 with keylock (the pitch is kept).
pub fn tempo_semitones(rate: f64, keylock: bool) -> f32 {
    if keylock || rate <= 0.0 {
        0.0
    } else {
        (12.0 * rate.log2()) as f32
    }
}

/// The key a deck actually plays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayedKey {
    /// Analysed key of the track.
    pub analysed: MusicalKey,
    /// Key heard: analysed + key shift + tempo part, rounded to a semitone.
    pub played: MusicalKey,
    /// Total shift in semitones before rounding.
    pub semitones: f32,
    /// Deviation from the rounded key in cents (−50 … 50).
    pub cents: f32,
}

impl PlayedKey {
    /// `played = analysed + key_shift + tempo part` (tempo part only
    /// without keylock: 12·log2(rate)).
    pub fn new(analysed: MusicalKey, key_shift: f32, rate: f64, keylock: bool) -> Self {
        let total = key_shift + tempo_semitones(rate, keylock);
        let rounded = total.round();
        Self {
            analysed,
            played: analysed.transposed(rounded as i32),
            semitones: total,
            cents: (total - rounded) * 100.0,
        }
    }

    /// More than ±25 cent away from the shown key (shown with "≈").
    pub fn approximate(&self) -> bool {
        self.cents.abs() > 25.0
    }
}

/// What "Key Sync" aims for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KeySyncTarget {
    /// Exactly the reference key.
    Same,
    /// Any harmonically compatible key (same, ±1 on the wheel, relative).
    #[default]
    Harmonic,
}

/// Smallest key shift (−6 … +6 semitones, searched 0, −1, +1, −2, +2 …, so
/// ties prefer going down) that makes the played key match `reference`.
/// `tempo` is the tempo part of the deck in semitones (see
/// [`tempo_semitones`]). `None` if no shift within ±6 works.
pub fn key_sync_shift(
    analysed: MusicalKey,
    tempo: f32,
    reference: MusicalKey,
    target: KeySyncTarget,
) -> Option<i32> {
    let tempo_round = tempo.round() as i32;
    (0..=6)
        .flat_map(|n| if n == 0 { vec![0] } else { vec![-n, n] })
        .find(|&s| {
            let played = analysed.transposed(s + tempo_round);
            match target {
                KeySyncTarget::Same => played == reference,
                KeySyncTarget::Harmonic => matches!(
                    played.compatibility(&reference),
                    Compatibility::Perfect | Compatibility::Compatible
                ),
            }
        })
}

/// How well two keys mix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compatibility {
    /// Same key.
    Perfect,
    /// ±1 on the wheel or relative major/minor.
    Compatible,
    /// ±2 (energy boost), usable with care.
    Energy,
    /// Not harmonically compatible.
    Clash,
}

/// Compute a normalised 12-bin chromagram of a mono signal.
pub fn chromagram(mono: &[f32], sample_rate: u32) -> [f32; 12] {
    const N: usize = 8192;
    let mut chroma = [0.0f32; 12];
    if mono.len() < N {
        return chroma;
    }
    let sr = sample_rate as f32;
    let hop = N; // non-overlapping frames are plenty for a whole-track average
    let mut planner = RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N);
    let window: Vec<f32> = (0..N)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos())
        .collect();
    // Pre-compute pitch class + weight for each bin in range.
    let bins: Vec<(usize, usize)> = (1..N / 2)
        .filter_map(|k| {
            let f = k as f32 * sr / N as f32;
            if !(55.0..=2000.0).contains(&f) {
                return None;
            }
            let midi = 69.0 + 12.0 * (f / 440.0).log2();
            let pc = (midi.round() as i32).rem_euclid(12) as usize;
            Some((k, pc))
        })
        .collect();
    let mut input = fft.make_input_vec();
    let mut buf = fft.make_output_vec();
    let mut scratch = fft.make_scratch_vec();
    let mut start = 0;
    while start + N <= mono.len() {
        for (i, c) in input.iter_mut().enumerate() {
            *c = mono[start + i] * window[i];
        }
        // Real-input FFT: half the work of a complex FFT.
        let _ = fft.process_with_scratch(&mut input, &mut buf, &mut scratch);
        let mut frame = [0.0f32; 12];
        for &(k, pc) in &bins {
            frame[pc] += buf[k].norm_sqr();
        }
        let total: f32 = frame.iter().sum();
        if total > 1e-9 {
            for (c, f) in chroma.iter_mut().zip(frame) {
                *c += (f / total).sqrt();
            }
        }
        start += hop;
    }
    let max = chroma.iter().cloned().fold(0.0f32, f32::max);
    if max > 0.0 {
        for c in &mut chroma {
            *c /= max;
        }
    }
    chroma
}

fn pearson(a: &[f32; 12], b: &[f32; 12]) -> f32 {
    let ma = a.iter().sum::<f32>() / 12.0;
    let mb = b.iter().sum::<f32>() / 12.0;
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        let x = a[i] - ma;
        let y = b[i] - mb;
        num += x * y;
        da += x * x;
        db += y * y;
    }
    if da <= 0.0 || db <= 0.0 {
        0.0
    } else {
        num / (da.sqrt() * db.sqrt())
    }
}

/// Best matching key for a chroma vector together with its correlation.
pub fn key_from_chroma(chroma: &[f32; 12]) -> Option<(MusicalKey, f32)> {
    if chroma.iter().all(|&c| c <= 0.0) {
        return None;
    }
    let mut best: Option<(MusicalKey, f32)> = None;
    for tonic in 0..12u8 {
        for minor in [false, true] {
            let profile = if minor {
                &MINOR_PROFILE
            } else {
                &MAJOR_PROFILE
            };
            let mut rotated = [0.0f32; 12];
            for (i, r) in rotated.iter_mut().enumerate() {
                *r = profile[(i + 12 - tonic as usize) % 12];
            }
            let c = pearson(chroma, &rotated);
            if best.is_none_or(|(_, b)| c > b) {
                best = Some((MusicalKey::new(tonic, minor), c));
            }
        }
    }
    best
}

/// Detect the key of a mono signal.
pub fn detect_key(mono: &[f32], sample_rate: u32) -> Option<MusicalKey> {
    let chroma = chromagram(mono, sample_rate);
    key_from_chroma(&chroma).and_then(|(k, c)| if c > 0.2 { Some(k) } else { None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn tones(freqs: &[(f32, f32)], seconds: f32, sr: u32) -> Vec<f32> {
        let n = (seconds * sr as f32) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / sr as f32;
                freqs.iter().map(|(f, a)| a * (TAU * f * t).sin()).sum()
            })
            .collect()
    }

    fn hz(midi: i32) -> f32 {
        440.0 * 2f32.powf((midi - 69) as f32 / 12.0)
    }

    #[test]
    fn camelot_mapping_matches_wheel() {
        assert_eq!(MusicalKey::new(0, false).camelot_string(), "8B"); // C
        assert_eq!(MusicalKey::new(9, true).camelot_string(), "8A"); // Am
        assert_eq!(MusicalKey::new(7, false).camelot_string(), "9B"); // G
        assert_eq!(MusicalKey::new(4, true).camelot_string(), "9A"); // Em
        assert_eq!(MusicalKey::new(5, false).camelot_string(), "7B"); // F
        assert_eq!(MusicalKey::new(11, false).camelot_string(), "1B"); // B
        assert_eq!(MusicalKey::new(8, true).camelot_string(), "1A"); // G#m
        assert_eq!(MusicalKey::new(1, false).camelot_string(), "3B"); // Db
    }

    #[test]
    fn camelot_roundtrip() {
        for t in 0..12 {
            for m in [false, true] {
                let k = MusicalKey::new(t, m);
                let (n, l) = k.camelot();
                assert_eq!(MusicalKey::from_camelot(n, l == 'A'), k);
                assert_eq!(MusicalKey::parse(&k.camelot_string()), Some(k));
                assert_eq!(MusicalKey::parse(&k.name()), Some(k));
            }
        }
    }

    #[test]
    fn parses_classic_names() {
        assert_eq!(MusicalKey::parse("F#m"), Some(MusicalKey::new(6, true)));
        assert_eq!(MusicalKey::parse("Bb"), Some(MusicalKey::new(10, false)));
        assert_eq!(MusicalKey::parse("Cmaj"), Some(MusicalKey::new(0, false)));
        assert_eq!(MusicalKey::parse("x"), None);
    }

    #[test]
    fn compatibility_rules() {
        let am = MusicalKey::parse("8A").unwrap();
        assert_eq!(am.compatibility(&am), Compatibility::Perfect);
        assert_eq!(
            am.compatibility(&MusicalKey::parse("9A").unwrap()),
            Compatibility::Compatible
        );
        assert_eq!(
            am.compatibility(&MusicalKey::parse("7A").unwrap()),
            Compatibility::Compatible
        );
        assert_eq!(
            am.compatibility(&MusicalKey::parse("8B").unwrap()),
            Compatibility::Compatible
        );
        assert_eq!(
            am.compatibility(&MusicalKey::parse("10A").unwrap()),
            Compatibility::Energy
        );
        assert_eq!(
            am.compatibility(&MusicalKey::parse("3B").unwrap()),
            Compatibility::Clash
        );
        assert_eq!(
            MusicalKey::parse("12A")
                .unwrap()
                .compatibility(&MusicalKey::parse("1A").unwrap()),
            Compatibility::Compatible
        );
    }

    #[test]
    fn detects_c_major_triad_with_scale() {
        // C major triad over two octaves plus passing scale tones.
        let mut f = vec![];
        for m in [48, 52, 55, 60, 64, 67] {
            f.push((hz(m), 0.3));
        }
        for m in [62, 65, 69, 71] {
            f.push((hz(m), 0.08));
        }
        let sig = tones(&f, 6.0, 22_050);
        assert_eq!(detect_key(&sig, 22_050), Some(MusicalKey::new(0, false)));
    }

    #[test]
    fn detects_a_minor() {
        let mut f = vec![];
        for m in [45, 57, 60, 64, 69] {
            f.push((hz(m), 0.3));
        }
        for m in [59, 62, 65] {
            f.push((hz(m), 0.06));
        }
        let sig = tones(&f, 6.0, 22_050);
        assert_eq!(detect_key(&sig, 22_050), Some(MusicalKey::new(9, true)));
    }

    #[test]
    fn silence_has_no_key() {
        assert_eq!(detect_key(&vec![0.0; 50_000], 44_100), None);
    }

    fn k(s: &str) -> MusicalKey {
        MusicalKey::parse(s).unwrap()
    }

    #[test]
    fn transposed_moves_by_semitones() {
        // 8B = C major, +1 = Db major = 3B.
        assert_eq!(k("8B").transposed(1), k("3B"));
        assert_eq!(k("8B").transposed(1).name(), "Db");
        for key in ["8B", "8A", "11A", "1B"] {
            assert_eq!(k(key).transposed(12), k(key));
            assert_eq!(k(key).transposed(-12), k(key));
        }
        assert!(k("8A").transposed(5).minor, "minor stays minor");
        assert!(!k("8B").transposed(-7).minor);
        // One semitone up = 7 steps on the wheel.
        assert_eq!(k("8A").transposed(1).camelot_string(), "3A");
        assert_eq!(k("10A").long_name(true), "h-Moll");
        assert_eq!(k("10A").long_name(false), "B minor");
    }

    #[test]
    fn played_key_with_and_without_keylock() {
        // Rate 1.06 ≈ +1.009 semitones without keylock.
        let p = PlayedKey::new(k("8B"), 0.0, 1.06, false);
        assert_eq!(p.played, k("3B"));
        assert!(p.cents.abs() < 2.0 && !p.approximate());
        // Keylock on: the tempo does not move the key.
        let p = PlayedKey::new(k("8B"), 0.0, 1.06, true);
        assert_eq!(p.played, k("8B"));
        // Key shift adds on top; 3 % slower ≈ −0.53 semitones → "≈".
        let p = PlayedKey::new(k("8A"), 2.0, 1.0, true);
        assert_eq!(p.played, k("8A").transposed(2));
        let p = PlayedKey::new(k("8A"), 0.0, 0.97, false);
        assert!(p.approximate(), "{}", p.cents);
    }

    #[test]
    fn key_sync_picks_the_smallest_shift() {
        let same = KeySyncTarget::Same;
        let harm = KeySyncTarget::Harmonic;
        // Already the same key.
        assert_eq!(key_sync_shift(k("8A"), 0.0, k("8A"), same), Some(0));
        // Camelot neighbour is already harmonic → no shift.
        assert_eq!(key_sync_shift(k("8A"), 0.0, k("9A"), harm), Some(0));
        // Relative key (8A ↔ 8B) is harmonic too.
        assert_eq!(key_sync_shift(k("8A"), 0.0, k("8B"), harm), Some(0));
        // Same key: 8A → 9A is +7 or −5 semitones; the smaller one wins.
        assert_eq!(key_sync_shift(k("8A"), 0.0, k("9A"), same), Some(-5));
        // 8A → 3A is +1 semitone.
        assert_eq!(key_sync_shift(k("8A"), 0.0, k("3A"), same), Some(1));
        // Tie (tritone, ±6): down wins.
        let a = MusicalKey::new(0, true);
        let b = MusicalKey::new(6, true);
        assert_eq!(key_sync_shift(a, 0.0, b, same), Some(-6));
        // Harmonic: 8A vs 6A clashes; −1 → 1A? no: smallest compatible shift.
        let s = key_sync_shift(k("8A"), 0.0, k("6A"), harm).unwrap();
        assert!(s.abs() <= 2, "{s}");
        let played = k("8A").transposed(s);
        assert!(matches!(
            played.compatibility(&k("6A")),
            Compatibility::Perfect | Compatibility::Compatible
        ));
        // The tempo part counts: playing +1 semitone faster, 3A → 3A needs −1.
        assert_eq!(key_sync_shift(k("3A"), 1.0, k("3A"), same), Some(-1));
        // Different mode never matches "same" within ±6 → None.
        assert_eq!(key_sync_shift(k("8A"), 0.0, k("8B"), same), None);
    }
}
