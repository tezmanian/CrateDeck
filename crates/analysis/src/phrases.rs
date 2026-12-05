//! Phrase analysis: from the beatgrid and the energy per bar, the track is
//! split into blocks of 8 bars and each block gets a role – intro, build-up,
//! drop/main part, break, outro. Neighbouring blocks with the same role
//! form one phrase. Pure functions, tested with synthetic signals.

use serde::{Deserialize, Serialize};

use crate::beatgrid::BeatGrid;

/// Bars per block.
pub const BLOCK_BARS: usize = 8;

/// Role of a phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum PhraseKind {
    /// Start of the track before the first main part.
    #[default]
    Intro,
    /// Rising energy before a main part.
    Build,
    /// Drop / main part (full energy).
    Main,
    /// Quieter part between main parts.
    Break,
    /// End of the track after the last main part.
    Outro,
}

impl PhraseKind {
    /// Stable name (database, export, search).
    pub fn as_str(self) -> &'static str {
        match self {
            PhraseKind::Intro => "intro",
            PhraseKind::Build => "build",
            PhraseKind::Main => "main",
            PhraseKind::Break => "break",
            PhraseKind::Outro => "outro",
        }
    }

    /// From [`PhraseKind::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "intro" => PhraseKind::Intro,
            "build" => PhraseKind::Build,
            "main" => PhraseKind::Main,
            "break" => PhraseKind::Break,
            "outro" => PhraseKind::Outro,
            _ => return None,
        })
    }
}

/// One phrase of a track.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Phrase {
    /// Start in seconds (a bar start).
    pub start: f64,
    /// End in seconds.
    pub end: f64,
    /// Role.
    pub kind: PhraseKind,
}

/// Loudness of each bar in dB (RMS), with the bar start times. Bars start
/// at the first downbeat of the grid and follow its tempo.
pub fn bar_energy(mono: &[f32], sample_rate: u32, grid: &BeatGrid) -> Vec<(f64, f32)> {
    let sr = sample_rate.max(1) as f64;
    let duration = mono.len() as f64 / sr;
    if grid.is_empty() || duration <= 0.0 {
        return Vec::new();
    }
    let first = grid.first_downbeat().max(0.0);
    let b0 = grid.beat_at(first).round();
    let mut out = Vec::new();
    let mut k = 0.0;
    loop {
        let t0 = grid.time_at(b0 + k * 4.0);
        let t1 = grid.time_at(b0 + (k + 1.0) * 4.0);
        if t1 <= t0 || t1 > duration + 1e-6 {
            break;
        }
        let (i0, i1) = ((t0 * sr) as usize, ((t1 * sr) as usize).min(mono.len()));
        let mut sum = 0.0f64;
        for &v in &mono[i0..i1] {
            sum += (v as f64) * (v as f64);
        }
        let rms = (sum / (i1 - i0).max(1) as f64).sqrt();
        out.push((t0, (20.0 * rms.max(1e-9).log10()) as f32));
        k += 1.0;
        if out.len() > 4096 {
            break;
        }
    }
    out
}

fn percentile(v: &[f32], p: f32) -> f32 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let i = ((s.len() - 1) as f32 * p).round() as usize;
    s[i.min(s.len() - 1)]
}

/// Phrases from the bar energies (`bars`: bar start and dB) and the track
/// length.
pub fn detect(bars: &[(f64, f32)], duration: f64) -> Vec<Phrase> {
    if bars.len() < BLOCK_BARS {
        return Vec::new();
    }
    // Blocks of 8 bars (the last one may be shorter).
    let blocks: Vec<(f64, f64, f32, f32, f32)> = bars
        .chunks(BLOCK_BARS)
        .enumerate()
        .map(|(b, c)| {
            let start = c[0].0;
            let end = bars
                .get((b + 1) * BLOCK_BARS)
                .map(|x| x.0)
                .unwrap_or(duration);
            let mean = c.iter().map(|x| x.1).sum::<f32>() / c.len() as f32;
            let half = c.len() / 2;
            let first = c[..half.max(1)].iter().map(|x| x.1).sum::<f32>() / half.max(1) as f32;
            let second =
                c[half..].iter().map(|x| x.1).sum::<f32>() / (c.len() - half).max(1) as f32;
            (start, end, mean, first, second)
        })
        .collect();
    let means: Vec<f32> = blocks.iter().map(|b| b.2).collect();
    let (lo, hi) = (percentile(&means, 0.1), percentile(&means, 0.9));
    let loud: Vec<bool> = if hi - lo < 3.0 {
        // No real dynamics: one main part.
        vec![true; blocks.len()]
    } else {
        let cut = lo + 0.6 * (hi - lo);
        means.iter().map(|m| *m >= cut).collect()
    };
    let first_loud = loud.iter().position(|l| *l);
    let last_loud = loud.iter().rposition(|l| *l);
    let mut kinds: Vec<PhraseKind> = (0..blocks.len())
        .map(|i| match (first_loud, last_loud) {
            _ if loud[i] => PhraseKind::Main,
            (Some(f), _) if i < f => PhraseKind::Intro,
            (_, Some(l)) if i > l => PhraseKind::Outro,
            (None, _) => PhraseKind::Main,
            _ => PhraseKind::Break,
        })
        .collect();
    // Build-up: the quiet block right before a main part whose energy rises
    // clearly – inside a break, or at the end of a longer intro.
    for i in 1..blocks.len() {
        if kinds[i] == PhraseKind::Main && kinds[i - 1] != PhraseKind::Main {
            let run_start = (0..i)
                .rev()
                .take_while(|j| kinds[*j] == kinds[i - 1])
                .last();
            let run_len = run_start.map(|s| i - s).unwrap_or(0);
            let rising = blocks[i - 1].4 - blocks[i - 1].3 >= 2.0;
            let in_break = kinds[i - 1] == PhraseKind::Break;
            if rising && (in_break || run_len >= 2) {
                kinds[i - 1] = PhraseKind::Build;
            }
        }
    }
    // Merge neighbours with the same role.
    let mut out: Vec<Phrase> = Vec::new();
    for (b, k) in blocks.iter().zip(kinds) {
        match out.last_mut() {
            Some(p) if p.kind == k => p.end = b.1,
            _ => out.push(Phrase {
                start: b.0,
                end: b.1,
                kind: k,
            }),
        }
    }
    out
}

/// Phrases of a track (mono samples, grid).
pub fn analyse(mono: &[f32], sample_rate: u32, grid: &BeatGrid) -> Vec<Phrase> {
    let duration = mono.len() as f64 / sample_rate.max(1) as f64;
    detect(&bar_energy(mono, sample_rate, grid), duration)
}

/// Mix-in and mix-out suggested by the phrases: the end of the intro and
/// the start of the outro (None where there is none).
pub fn mix_suggestion(phrases: &[Phrase]) -> (Option<f64>, Option<f64>) {
    let mix_in = phrases
        .first()
        .filter(|p| p.kind == PhraseKind::Intro && phrases.len() > 1)
        .map(|p| p.end);
    let mix_out = phrases
        .last()
        .filter(|p| p.kind == PhraseKind::Outro && phrases.len() > 1)
        .map(|p| p.start);
    (mix_in, mix_out)
}

/// Phrase borders for hot cues: the start of every phrase, in order.
pub fn cue_points(phrases: &[Phrase]) -> Vec<f64> {
    phrases.iter().map(|p| p.start).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::beat_pattern;

    const SR: u32 = 22_050;
    const BPM: f64 = 128.0;

    /// A track of sections: (bars, gain).
    fn track(sections: &[(usize, f32)]) -> (Vec<f32>, BeatGrid) {
        let bar = 4.0 * 60.0 / BPM;
        let bars: usize = sections.iter().map(|s| s.0).sum();
        let mut x = beat_pattern(BPM, 0.0, bars as f64 * bar + 0.01, SR, &[220.0, 330.0]);
        let mut t = 0.0;
        for (n, g) in sections {
            let (i0, i1) = (
                (t * SR as f64) as usize,
                (((t + *n as f64 * bar) * SR as f64) as usize).min(x.len()),
            );
            for v in &mut x[i0..i1] {
                *v *= g;
            }
            t += *n as f64 * bar;
        }
        (x, BeatGrid::constant(BPM, 0.0))
    }

    fn kinds(p: &[Phrase]) -> Vec<(PhraseKind, usize)> {
        let bar = 4.0 * 60.0 / BPM;
        p.iter()
            .map(|x| (x.kind, ((x.end - x.start) / bar).round() as usize))
            .collect()
    }

    #[test]
    fn quiet_loud_quiet_is_intro_main_outro() {
        let (x, g) = track(&[(32, 0.1), (64, 1.0), (32, 0.1)]);
        let p = analyse(&x, SR, &g);
        assert_eq!(
            kinds(&p),
            vec![
                (PhraseKind::Intro, 32),
                (PhraseKind::Main, 64),
                (PhraseKind::Outro, 32)
            ]
        );
        let bar = 4.0 * 60.0 / BPM;
        assert!((p[1].start - 32.0 * bar).abs() < 0.01);
        let (mi, mo) = mix_suggestion(&p);
        assert!((mi.unwrap() - 32.0 * bar).abs() < 0.01);
        assert!((mo.unwrap() - 96.0 * bar).abs() < 0.01);
        assert_eq!(cue_points(&p).len(), 3);
    }

    #[test]
    fn break_and_build_up_between_drops() {
        // Intro, drop, break, a rising block, drop, outro.
        let bar = 4.0 * 60.0 / BPM;
        let (mut x, g) = track(&[
            (16, 0.1),
            (32, 1.0),
            (16, 0.1),
            (8, 0.1),
            (32, 1.0),
            (16, 0.1),
        ]);
        // The 8 bars before the second drop rise (second half louder).
        let i0 = ((64.0 + 4.0) * bar * SR as f64) as usize;
        let i1 = ((72.0) * bar * SR as f64) as usize;
        for v in &mut x[i0..i1] {
            *v *= 3.0;
        }
        let p = analyse(&x, SR, &g);
        assert_eq!(
            kinds(&p),
            vec![
                (PhraseKind::Intro, 16),
                (PhraseKind::Main, 32),
                (PhraseKind::Break, 16),
                (PhraseKind::Build, 8),
                (PhraseKind::Main, 32),
                (PhraseKind::Outro, 16)
            ]
        );
    }

    #[test]
    fn flat_or_short_tracks() {
        let (x, g) = track(&[(64, 1.0)]);
        assert_eq!(kinds(&analyse(&x, SR, &g)), vec![(PhraseKind::Main, 64)]);
        let (x, g) = track(&[(4, 1.0)]);
        assert!(analyse(&x, SR, &g).is_empty());
        assert!(analyse(&x, SR, &BeatGrid::default()).is_empty());
        assert_eq!(mix_suggestion(&[]), (None, None));
        for k in ["intro", "build", "main", "break", "outro"] {
            assert_eq!(PhraseKind::parse(k).unwrap().as_str(), k);
        }
    }
}
