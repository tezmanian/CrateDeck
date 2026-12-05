//! Where the vocals are: the RMS of the separated vocal stem over short
//! windows, a threshold relative to its loud parts with hysteresis, short
//! gaps filled and short blips dropped. Only used when stems exist – there
//! is no separate vocal detector.

/// Window length in seconds.
const WIN: f64 = 0.05;
/// Gaps shorter than this inside singing are filled (seconds).
const FILL: f64 = 1.5;
/// Regions shorter than this are dropped (seconds).
const MIN_LEN: f64 = 1.0;

/// Vocal regions `(start, end)` in seconds from the mono vocal stem.
pub fn regions(vocal: &[f32], sample_rate: u32) -> Vec<(f64, f64)> {
    let sr = sample_rate.max(1) as f64;
    let win = ((WIN * sr) as usize).max(1);
    let db: Vec<f32> = vocal
        .chunks(win)
        .map(|c| {
            let e = c.iter().map(|v| v * v).sum::<f32>() / c.len().max(1) as f32;
            10.0 * e.max(1e-12).log10()
        })
        .collect();
    if db.is_empty() {
        return Vec::new();
    }
    let mut sorted = db.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let loud = sorted[((sorted.len() - 1) as f32 * 0.95) as usize];
    // Separation leaves quiet bleed: only clearly audible parts count.
    if loud < -45.0 {
        return Vec::new();
    }
    let on = (loud - 20.0).max(-45.0);
    let off = on - 6.0;
    // Hysteresis.
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut start: Option<usize> = None;
    for (i, &d) in db.iter().enumerate() {
        match start {
            None if d >= on => start = Some(i),
            Some(s) if d < off => {
                out.push((s as f64 * WIN, i as f64 * WIN));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s as f64 * WIN, db.len() as f64 * WIN));
    }
    // Smooth: fill short gaps, then drop blips.
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for r in out {
        match merged.last_mut() {
            Some(m) if r.0 - m.1 < FILL => m.1 = r.1,
            _ => merged.push(r),
        }
    }
    let end = vocal.len() as f64 / sr;
    merged
        .into_iter()
        .filter(|r| r.1 - r.0 >= MIN_LEN)
        .map(|(a, b)| (a, b.min(end)))
        .collect()
}

/// Is there singing between `t0` and `t1`?
pub fn any_in(regions: &[(f64, f64)], t0: f64, t1: f64) -> bool {
    regions.iter().any(|r| r.0 < t1 && r.1 > t0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 16_000;

    /// A synthetic vocal stem: sung parts (a vibrato tone with syllable
    /// gaps) over quiet separation bleed.
    fn stem(secs: f64, sung: &[(f64, f64)]) -> Vec<f32> {
        let n = (secs * SR as f64) as usize;
        let mut noise = 0x2545_f491u32;
        (0..n)
            .map(|i| {
                let t = i as f64 / SR as f64;
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let bleed = (noise as f32 / u32::MAX as f32 - 0.5) * 0.002;
                let singing = sung.iter().any(|(a, b)| t >= *a && t < *b);
                // Short syllable gaps (0.2 s every 1.2 s) are filled.
                let syllable = (t % 1.2) < 1.0;
                let v = if singing && syllable {
                    0.3 * (std::f64::consts::TAU * (220.0 + 5.0 * (t * 6.0).sin()) * t).sin() as f32
                } else {
                    0.0
                };
                v + bleed
            })
            .collect()
    }

    #[test]
    fn sung_parts_are_found_and_bleed_is_ignored() {
        let x = stem(60.0, &[(16.0, 30.0), (40.0, 52.0), (55.0, 55.3)]);
        let r = regions(&x, SR);
        assert_eq!(r.len(), 2, "{r:?}");
        assert!(
            (r[0].0 - 16.0).abs() < 0.2 && (r[0].1 - 30.0).abs() < 0.4,
            "{r:?}"
        );
        assert!(
            (r[1].0 - 40.0).abs() < 0.2 && (r[1].1 - 52.0).abs() < 0.4,
            "{r:?}"
        );
        assert!(!any_in(&r, 0.0, 15.0), "intro without vocals");
        assert!(any_in(&r, 20.0, 21.0));
    }

    #[test]
    fn instrumental_has_no_regions() {
        assert!(regions(&stem(30.0, &[]), SR).is_empty());
        assert!(regions(&[], SR).is_empty());
    }
}
