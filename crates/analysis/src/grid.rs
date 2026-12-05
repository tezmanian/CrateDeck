//! Manual beatgrid corrections – pure math, no UI or engine dependencies.
//!
//! A grid is constant: a tempo (`bpm`) and the position of a downbeat
//! (`offset`, seconds). Beats lie at `offset + k · 60/bpm` for every integer
//! `k` (also negative), beats with `k % 4 == 0` start a bar. After every edit
//! the offset is normalised to the **first downbeat ≥ 0**, i.e. into
//! `[0, 4 beats)`; shifting by whole bars keeps both the beats and the bar
//! count unchanged.

pub use crate::beatgrid::{BeatGrid, Beats, GridMarker};

/// Beats per bar (4/4).
pub const BEATS_PER_BAR: i64 = 4;
/// Lowest / highest tempo accepted for manual input.
pub const BPM_RANGE: (f64, f64) = (20.0, 400.0);

/// A constant beatgrid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    /// Tempo in BPM (> 0).
    pub bpm: f64,
    /// A downbeat (beat index 0) in seconds.
    pub offset: f64,
}

impl Grid {
    /// Create a grid and normalise the offset.
    pub fn new(bpm: f64, offset: f64) -> Self {
        Self { bpm, offset }.normalized()
    }

    /// Length of one beat in seconds.
    pub fn beat_len(&self) -> f64 {
        60.0 / self.bpm
    }

    /// Length of one bar in seconds.
    pub fn bar_len(&self) -> f64 {
        self.beat_len() * BEATS_PER_BAR as f64
    }

    /// Fractional beat index at a position (0 = the downbeat at `offset`).
    pub fn beat_index(&self, pos: f64) -> f64 {
        (pos - self.offset) / self.beat_len()
    }

    /// Position of beat `k`.
    pub fn beat_pos(&self, k: i64) -> f64 {
        self.offset + k as f64 * self.beat_len()
    }

    /// Index of the beat nearest to a position.
    pub fn nearest_beat(&self, pos: f64) -> i64 {
        self.beat_index(pos).round() as i64
    }

    /// Offset moved to the first downbeat ≥ 0 (whole bars only).
    pub fn normalized(self) -> Self {
        if self.bpm.is_nan() || self.bpm <= 0.0 || !self.offset.is_finite() {
            return self;
        }
        let bar = self.bar_len();
        let mut offset = self.offset.rem_euclid(bar);
        // Rounding: a value a hair below one bar is the bar start itself.
        if bar - offset < 1e-9 {
            offset = 0.0;
        }
        Self {
            bpm: self.bpm,
            offset,
        }
    }

    /// "Downbeat here": `pos` becomes the start of a bar.
    pub fn downbeat_here(self, pos: f64) -> Self {
        Self {
            bpm: self.bpm,
            offset: pos,
        }
        .normalized()
    }

    /// "Beat here": the nearest beat moves onto `pos`; the bar count stays.
    pub fn beat_here(self, pos: f64) -> Self {
        let k = self.nearest_beat(pos);
        Self {
            bpm: self.bpm,
            offset: self.offset + (pos - self.beat_pos(k)),
        }
        .normalized()
    }

    /// Shift the whole grid by `ms` milliseconds (positive = later).
    pub fn nudge_ms(self, ms: f64) -> Self {
        Self {
            bpm: self.bpm,
            offset: self.offset + ms / 1000.0,
        }
        .normalized()
    }

    /// New tempo; the point `anchor` (e.g. the play position) keeps its
    /// place in the grid, so the beats around it stay where they are and the
    /// grid stretches around it. The bar count is preserved.
    pub fn with_bpm_at(self, bpm: f64, anchor: f64) -> Self {
        let bpm = bpm.clamp(BPM_RANGE.0, BPM_RANGE.1);
        let b = self.beat_index(anchor);
        Self {
            bpm,
            offset: anchor - b * 60.0 / bpm,
        }
        .normalized()
    }

    /// Change the tempo by `delta` BPM around `anchor`.
    pub fn adjust_bpm(self, delta: f64, anchor: f64) -> Self {
        // Round to 1/1000 BPM so repeated ±0.01 steps don't drift.
        let bpm = ((self.bpm + delta) * 1000.0).round() / 1000.0;
        self.with_bpm_at(bpm, anchor)
    }

    /// Double the tempo (87 → 174). The downbeat at `offset` stays a
    /// downbeat; every old bar start is still a bar start.
    pub fn doubled(self) -> Self {
        Self {
            bpm: (self.bpm * 2.0).min(BPM_RANGE.1),
            offset: self.offset,
        }
        .normalized()
    }

    /// Halve the tempo (174 → 87). The downbeat at `offset` stays a downbeat
    /// (bars become twice as long, so every second old bar start remains).
    pub fn halved(self) -> Self {
        Self {
            bpm: (self.bpm / 2.0).max(BPM_RANGE.0),
            offset: self.offset,
        }
        .normalized()
    }
}

/// Parse a typed BPM value ("128", "127,5", "127.50").
pub fn parse_bpm(text: &str) -> Option<f64> {
    let v: f64 = text.trim().replace(',', ".").parse().ok()?;
    (v >= BPM_RANGE.0 && v <= BPM_RANGE.1).then_some(v)
}

/// Tap tempo: BPM from the mean of the last 4–8 tap intervals.
#[derive(Debug, Clone, Default)]
pub struct TapTempo {
    taps: Vec<f64>,
}

impl TapTempo {
    /// A pause longer than this starts a new measurement (seconds).
    pub const RESET_AFTER: f64 = 2.0;
    /// Taps needed before a tempo is reported.
    pub const MIN_TAPS: usize = 4;
    /// Intervals averaged at most.
    pub const MAX_INTERVALS: usize = 8;

    /// Register a tap at time `t` (seconds, monotonic). Returns the tempo
    /// once at least [`Self::MIN_TAPS`] taps are in.
    pub fn tap(&mut self, t: f64) -> Option<f64> {
        if self
            .taps
            .last()
            .is_some_and(|&last| t - last > Self::RESET_AFTER || t <= last)
        {
            self.taps.clear();
        }
        self.taps.push(t);
        if self.taps.len() > Self::MAX_INTERVALS + 1 {
            self.taps.remove(0);
        }
        self.bpm()
    }

    /// Current tempo estimate (None with fewer than 4 taps).
    pub fn bpm(&self) -> Option<f64> {
        if self.taps.len() < Self::MIN_TAPS {
            return None;
        }
        let n = self.taps.len() - 1;
        let mean = (self.taps[n] - self.taps[0]) / n as f64;
        (mean > 0.0).then(|| 60.0 / mean)
    }

    /// Number of taps in the current measurement.
    pub fn count(&self) -> usize {
        self.taps.len()
    }

    /// Is the measurement stale at time `t` (next tap starts over)?
    pub fn expired(&self, t: f64) -> bool {
        self.taps.last().is_some_and(|&l| t - l > Self::RESET_AFTER)
    }

    /// Forget all taps.
    pub fn reset(&mut self) {
        self.taps.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f64 = 1e-4; // 0.1 ms

    fn is_downbeat(g: &Grid, pos: f64) -> bool {
        let b = g.beat_index(pos);
        (b - b.round()).abs() * g.beat_len() < TOL && (b.round() as i64).rem_euclid(4) == 0
    }

    #[test]
    fn downbeat_here_normalises() {
        let g = Grid::new(128.0, 0.31);
        for pos in [0.05, 1.234, 37.5, 200.0] {
            let n = g.downbeat_here(pos);
            assert!(n.offset >= 0.0 && n.offset < n.bar_len(), "{n:?}");
            assert!(is_downbeat(&n, pos), "pos {pos} not a downbeat in {n:?}");
            assert_eq!(n.bpm, 128.0);
        }
    }

    #[test]
    fn beat_here_keeps_bar_count() {
        let g = Grid::new(120.0, 0.0); // beats every 0.5 s, bars every 2 s
                                       // 10.52 s is nearest to beat 21 (10.5 s), which is beat 2 of bar 6.
        let n = g.beat_here(10.52);
        let k = n.nearest_beat(10.52);
        assert!((n.beat_pos(k) - 10.52).abs() < TOL);
        assert_eq!(k.rem_euclid(4), 21_i64.rem_euclid(4));
        assert!(n.offset >= 0.0 && n.offset < n.bar_len());
    }

    #[test]
    fn nudge_moves_offset_only() {
        let g = Grid::new(124.0, 1.0);
        let n = g.nudge_ms(10.0).nudge_ms(-1.0);
        assert_eq!(n.bpm, 124.0);
        assert!((n.offset - 1.009).abs() < 1e-9);
        // Negative offsets wrap by whole bars.
        let w = Grid::new(120.0, 0.0).nudge_ms(-10.0);
        assert!((w.offset - (2.0 - 0.01)).abs() < 1e-9);
    }

    #[test]
    fn bpm_change_keeps_anchor_beat() {
        let g = Grid::new(126.0, 0.42);
        let anchor = g.beat_pos(97); // a beat far into the track
        for d in [0.01, -0.01, 0.1, -0.1, 3.0] {
            let n = g.adjust_bpm(d, anchor);
            assert!((n.bpm - (126.0 + d)).abs() < 1e-9);
            let b = n.beat_index(anchor);
            assert!(
                (b - b.round()).abs() * n.beat_len() < TOL,
                "anchor drifted by {} s",
                (b - b.round()) * n.beat_len()
            );
            assert_eq!((b.round() as i64).rem_euclid(4), 97_i64.rem_euclid(4));
        }
        // A point between beats keeps its fractional position too.
        let mid = anchor + 0.123;
        let n = g.with_bpm_at(127.0, mid);
        assert!(
            (n.beat_index(mid).rem_euclid(1.0) - g.beat_index(mid).rem_euclid(1.0)).abs() < 1e-6
        );
    }

    #[test]
    fn double_and_halve_keep_downbeats() {
        let g = Grid::new(87.0, 0.5);
        let d = g.doubled();
        assert_eq!(d.bpm, 174.0);
        for bar in 0..20 {
            let pos = g.beat_pos(bar * 4);
            assert!(is_downbeat(&d, pos), "bar {bar} lost after ×2");
        }
        let h = d.halved();
        assert_eq!(h.bpm, 87.0);
        for bar in 0..20 {
            assert!(
                is_downbeat(&h, g.beat_pos(bar * 4)),
                "bar {bar} lost after ×2 ÷2"
            );
        }
        // ÷2: the reference downbeat and every second bar start remain.
        let h2 = Grid::new(174.0, 0.3).halved();
        assert!(is_downbeat(&h2, 0.3));
        assert!(is_downbeat(
            &h2,
            0.3 + 2.0 * Grid::new(174.0, 0.0).bar_len()
        ));
    }

    #[test]
    fn tap_tempo_even_and_jittery() {
        let mut t = TapTempo::default();
        let iv = 60.0 / 128.0;
        assert_eq!(t.tap(10.0), None);
        assert_eq!(t.tap(10.0 + iv), None);
        assert_eq!(t.tap(10.0 + 2.0 * iv), None);
        let b = t.tap(10.0 + 3.0 * iv).expect("4 taps");
        assert!((b - 128.0).abs() < 1e-6);

        // ±15 ms jitter over 9 taps averages out to within 1 BPM.
        let mut t = TapTempo::default();
        let jitter = [
            0.0, 0.012, -0.009, 0.015, -0.014, 0.004, -0.006, 0.01, -0.003,
        ];
        let mut last = None;
        for (i, j) in jitter.iter().enumerate() {
            last = t.tap(100.0 + i as f64 * iv + j);
        }
        let b = last.unwrap();
        assert!((b - 128.0).abs() < 1.0, "{b}");

        // A pause of more than 2 s starts over.
        assert_eq!(t.tap(200.0), None);
        assert_eq!(t.count(), 1);
    }

    #[test]
    fn parse_bpm_input() {
        assert_eq!(parse_bpm("128"), Some(128.0));
        assert_eq!(parse_bpm(" 127,5 "), Some(127.5));
        assert_eq!(parse_bpm("abc"), None);
        assert_eq!(parse_bpm("5"), None);
    }
}
