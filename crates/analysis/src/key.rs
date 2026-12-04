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
}
