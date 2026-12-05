//! Flexible beatgrid: tempo changes inside a track.
//!
//! A [`BeatGrid`] is a list of [`GridMarker`]s sorted by time. Every marker
//! sits on a whole beat (`beat`, the beat index; `beat % 4 == 0` starts a
//! bar). Between two markers the beat index runs linearly with time, so the
//! tempo of a section is fixed by its two markers and the beat sequence is
//! continuous at every marker (no jump, no gap). The tempo after the last
//! marker (and before the first) is that marker's `bpm`.
//!
//! A grid with **one** marker is exactly the constant grid of
//! [`crate::grid::Grid`] (tempo plus first downbeat), so everything that
//! worked with a constant grid behaves the same.
//!
//! All lookups are binary searches and never allocate, so the audio thread
//! can use them.

use serde::{Deserialize, Serialize};

use crate::grid::{Grid, BEATS_PER_BAR, BPM_RANGE};

/// One marker: from `time` on the grid runs at `bpm`, and `time` is beat
/// number `beat`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GridMarker {
    /// Position in the track (seconds).
    pub time: f64,
    /// Beat index at `time` (`% 4 == 0` = bar start).
    pub beat: i64,
    /// Tempo of the section that starts here. For every marker but the last
    /// it equals the tempo given by the next marker.
    pub bpm: f64,
}

/// A beatgrid made of one or more markers (empty = no tempo known).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct BeatGrid {
    /// Markers, sorted by time (and beat).
    pub markers: Vec<GridMarker>,
}

/// Smallest distance between two markers (seconds).
const MIN_GAP: f64 = 0.05;

impl BeatGrid {
    /// A constant grid (one marker), normalised like [`Grid::new`]: the
    /// marker is the first downbeat ≥ 0 and has beat index 0.
    pub fn constant(bpm: f64, offset: f64) -> Self {
        if !(bpm.is_finite() && bpm > 0.0 && offset.is_finite()) {
            return Self::default();
        }
        let g = Grid::new(bpm, offset);
        Self {
            markers: vec![GridMarker {
                time: g.offset,
                beat: 0,
                bpm: g.bpm,
            }],
        }
    }

    /// The constant grid `g` as a beatgrid.
    pub fn from_grid(g: Grid) -> Self {
        Self::constant(g.bpm, g.offset)
    }

    /// Build from markers: invalid ones are dropped, the rest sorted. Markers
    /// must increase in time *and* beat. A single marker is normalised like a
    /// constant grid; the tempo of every section but the last is taken from
    /// its two markers.
    pub fn from_markers(mut v: Vec<GridMarker>) -> Self {
        v.retain(|m| m.time.is_finite() && m.bpm.is_finite() && m.bpm > 0.0);
        v.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut out: Vec<GridMarker> = Vec::with_capacity(v.len());
        for m in v {
            match out.last() {
                Some(l) if m.time - l.time < MIN_GAP || m.beat <= l.beat => continue,
                _ => out.push(m),
            }
        }
        if out.len() == 1 {
            let m = out[0];
            return Self::constant(m.bpm, m.time - m.beat as f64 * 60.0 / m.bpm);
        }
        for i in 0..out.len().saturating_sub(1) {
            let (a, b) = (out[i], out[i + 1]);
            out[i].bpm = (b.beat - a.beat) as f64 * 60.0 / (b.time - a.time);
        }
        Self { markers: out }
    }

    /// Build from tempo points `(time, bpm, bar position)` as in rekordbox
    /// (`Inizio`, `Bpm`, `Battito` 1–4) or Traktor grid markers. The beat
    /// count between two points is rounded to whole beats (and to the bar
    /// position of the next point when known), so the grid is continuous.
    pub fn from_tempo_points(points: &[(f64, f64, Option<u8>)]) -> Self {
        let mut pts: Vec<(f64, f64, Option<u8>)> = points
            .iter()
            .copied()
            .filter(|p| p.0.is_finite() && p.1.is_finite() && p.1 > 0.0)
            .collect();
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some(first) = pts.first() else {
            return Self::default();
        };
        let mut beat = first.2.map(|b| (b.clamp(1, 4) - 1) as i64).unwrap_or(0);
        let mut markers = vec![GridMarker {
            time: first.0,
            beat,
            bpm: first.1,
        }];
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let raw = (b.0 - a.0) * a.1 / 60.0;
            let mut n = raw.round().max(1.0) as i64;
            if let Some(bar) = b.2 {
                // Nearest count that puts the point on its bar position.
                let want = (bar.clamp(1, 4) - 1) as i64;
                let cands = (n - 2..=n + 2).filter(|c| *c >= 1);
                if let Some(c) = cands
                    .filter(|c| (beat + c).rem_euclid(BEATS_PER_BAR) == want)
                    .min_by(|x, y| (*x as f64 - raw).abs().total_cmp(&(*y as f64 - raw).abs()))
                {
                    n = c;
                }
            }
            beat += n;
            markers.push(GridMarker {
                time: b.0,
                beat,
                bpm: b.1,
            });
        }
        Self::from_markers(markers)
    }

    /// No tempo known.
    pub fn is_empty(&self) -> bool {
        self.markers.is_empty()
    }

    /// More than one marker (tempo changes inside the track).
    pub fn is_variable(&self) -> bool {
        self.markers.len() > 1
    }

    /// Index of the section that contains `t` (0 before the first marker).
    #[inline]
    pub fn section(&self, t: f64) -> usize {
        self.markers
            .partition_point(|m| m.time <= t)
            .saturating_sub(1)
    }

    #[inline]
    fn section_of_beat(&self, b: f64) -> usize {
        self.markers
            .partition_point(|m| m.beat as f64 <= b)
            .saturating_sub(1)
    }

    /// Beats per second of section `i`.
    #[inline]
    fn bps(&self, i: usize) -> f64 {
        let m = &self.markers;
        if i + 1 < m.len() {
            (m[i + 1].beat - m[i].beat) as f64 / (m[i + 1].time - m[i].time)
        } else {
            m[i].bpm / 60.0
        }
    }

    /// Fractional beat index at `time` (0 without a grid).
    #[inline]
    pub fn beat_at(&self, time: f64) -> f64 {
        if self.markers.is_empty() {
            return 0.0;
        }
        let i = self.section(time);
        let m = &self.markers[i];
        m.beat as f64 + (time - m.time) * self.bps(i)
    }

    /// Time of a (fractional) beat index.
    #[inline]
    pub fn time_at(&self, beat: f64) -> f64 {
        if self.markers.is_empty() {
            return 0.0;
        }
        let i = self.section_of_beat(beat);
        let m = &self.markers[i];
        m.time + (beat - m.beat as f64) / self.bps(i)
    }

    /// Local tempo at `time` (0 without a grid).
    #[inline]
    pub fn bpm_at(&self, time: f64) -> f64 {
        if self.markers.is_empty() {
            return 0.0;
        }
        self.bps(self.section(time)) * 60.0
    }

    /// Length of the beat at `time` in seconds (0.5 without a grid).
    #[inline]
    pub fn beat_len_at(&self, time: f64) -> f64 {
        let b = self.bpm_at(time);
        if b > 0.0 {
            60.0 / b
        } else {
            0.5
        }
    }

    /// Time of the beat nearest to `time`.
    #[inline]
    pub fn nearest_beat_time(&self, time: f64) -> f64 {
        self.time_at(self.beat_at(time).round())
    }

    /// Start of the bar that contains `time`.
    #[inline]
    pub fn bar_start_at(&self, time: f64) -> f64 {
        let b = self.beat_at(time) + 1e-9;
        self.time_at((b / BEATS_PER_BAR as f64).floor() * BEATS_PER_BAR as f64)
    }

    /// First bar start at or after `time`.
    #[inline]
    pub fn next_bar_start(&self, time: f64) -> f64 {
        let b = self.beat_at(time) - 1e-9;
        self.time_at((b / BEATS_PER_BAR as f64).ceil() * BEATS_PER_BAR as f64)
    }

    /// The whole beats between `t0` and `t1`: `(time, beat index)`.
    pub fn beats_in(&self, t0: f64, t1: f64) -> Beats<'_> {
        if self.markers.is_empty() || t1 < t0 {
            return Beats {
                grid: self,
                k: 1,
                end: 0,
            };
        }
        Beats {
            grid: self,
            k: (self.beat_at(t0) - 1e-9).ceil() as i64,
            end: (self.beat_at(t1) + 1e-9).floor() as i64,
        }
    }

    /// Slowest and fastest tempo of the sections.
    pub fn bpm_range(&self) -> (f64, f64) {
        (0..self.markers.len())
            .map(|i| self.bps(i) * 60.0)
            .fold((f64::MAX, 0.0f64), |(lo, hi), b| (lo.min(b), hi.max(b)))
    }

    /// Main tempo: the marker tempo for a constant grid, else the mean
    /// tempo from the first to the last marker (for display and sorting).
    pub fn main_bpm(&self) -> f64 {
        match self.markers.as_slice() {
            [] => 0.0,
            [m] => m.bpm,
            [a, .., b] => (b.beat - a.beat) as f64 * 60.0 / (b.time - a.time),
        }
    }

    /// Main tempo over a whole track of `duration` seconds (mean tempo from
    /// the first beat to the end): what the track mostly plays at.
    pub fn main_bpm_over(&self, duration: f64) -> f64 {
        if !self.is_variable() || duration <= 0.0 {
            return self.main_bpm();
        }
        let start = self.markers[0].time.max(0.0);
        if duration - start < 1.0 {
            return self.main_bpm();
        }
        (self.beat_at(duration) - self.beat_at(start)) * 60.0 / (duration - start)
    }

    /// First bar start at or after 0 s (the `grid_offset` of a constant grid).
    pub fn first_downbeat(&self) -> f64 {
        if self.markers.is_empty() {
            return 0.0;
        }
        self.next_bar_start(0.0)
    }

    /// The constant grid of the section around `time` (numbering kept).
    pub fn section_grid(&self, time: f64) -> Option<Grid> {
        if self.markers.is_empty() {
            return None;
        }
        let i = self.section(time);
        let m = self.markers[i];
        let bpm = self.bps(i) * 60.0;
        Some(Grid {
            bpm,
            offset: m.time - m.beat as f64 * 60.0 / bpm,
        })
    }

    /// Previous marker before `time` (a little tolerance, so it can be
    /// pressed repeatedly).
    pub fn prev_marker(&self, time: f64) -> Option<f64> {
        self.markers
            .iter()
            .rev()
            .map(|m| m.time)
            .find(|t| *t < time - 0.05)
    }

    /// Next marker after `time`.
    pub fn next_marker(&self, time: f64) -> Option<f64> {
        self.markers
            .iter()
            .map(|m| m.time)
            .find(|t| *t > time + 0.05)
    }

    // ----- editing ------------------------------------------------------
    // Every edit returns a new grid. With one marker the edits are exactly
    // those of the constant `Grid`; with several they act on the section
    // that contains the position, and later markers stay where they are in
    // the music.

    fn as_constant(&self) -> Option<Grid> {
        let m = self.markers.first()?;
        Some(Grid::new(m.bpm, m.time - m.beat as f64 * 60.0 / m.bpm))
    }

    /// Move beat `k` to `time`: the start marker of its section moves so
    /// that beat `k` lands there (the next marker stays).
    fn move_beat_to(&self, k: i64, time: f64) -> Self {
        let tk = self.time_at(k as f64);
        let i = self.section(tk + 1e-9);
        let mut m = self.markers.clone();
        let shift = time - tk;
        let delta = if (m[i].time - tk).abs() < 1e-9 || i + 1 >= m.len() {
            shift
        } else {
            // Next marker fixed: beat k moves by delta·(t_next−tk)/(t_next−t_i).
            let (ti, tn) = (m[i].time, m[i + 1].time);
            if (tn - tk).abs() < 1e-9 {
                return self.clone();
            }
            shift * (tn - ti) / (tn - tk)
        };
        m[i].time += delta;
        self.checked(m, i)
    }

    /// Accept moved markers only if the order stays valid.
    fn checked(&self, m: Vec<GridMarker>, i: usize) -> Self {
        let ok_prev = i == 0 || m[i].time - m[i - 1].time >= MIN_GAP;
        let ok_next = i + 1 >= m.len() || m[i + 1].time - m[i].time >= MIN_GAP;
        if ok_prev && ok_next {
            Self::from_markers(m)
        } else {
            self.clone()
        }
    }

    /// The nearest beat moves onto `pos` ("beat here").
    pub fn beat_here(&self, pos: f64) -> Self {
        if let (false, Some(g)) = (self.is_variable(), self.as_constant()) {
            return Self::from_grid(g.beat_here(pos));
        }
        if self.is_empty() {
            return self.clone();
        }
        let k = self.beat_at(pos).round() as i64;
        self.move_beat_to(k, pos)
    }

    /// The nearest beat moves onto `pos` and becomes the 1 of a bar.
    pub fn downbeat_here(&self, pos: f64) -> Self {
        if let (false, Some(g)) = (self.is_variable(), self.as_constant()) {
            return Self::from_grid(g.downbeat_here(pos));
        }
        if self.is_empty() {
            return self.clone();
        }
        let k = self.beat_at(pos).round() as i64;
        let moved = self.move_beat_to(k, pos);
        let r = k.rem_euclid(BEATS_PER_BAR);
        Self::from_markers(
            moved
                .markers
                .into_iter()
                .map(|m| GridMarker {
                    beat: m.beat - r,
                    ..m
                })
                .collect(),
        )
    }

    /// Shift the beats around `pos` by `secs` (the section start moves).
    pub fn nudged(&self, pos: f64, secs: f64) -> Self {
        if let (false, Some(g)) = (self.is_variable(), self.as_constant()) {
            return Self::from_grid(g.nudge_ms(secs * 1000.0));
        }
        if self.is_empty() {
            return self.clone();
        }
        let k = self.beat_at(pos).round() as i64;
        self.move_beat_to(k, self.time_at(k as f64) + secs)
    }

    /// New tempo for the section around `anchor`. The last section keeps
    /// the beat at `anchor` in place; an inner section keeps its end (the
    /// next marker) and moves its start marker.
    pub fn with_bpm_at(&self, bpm: f64, anchor: f64) -> Self {
        if let (false, Some(g)) = (self.is_variable(), self.as_constant()) {
            return Self::from_grid(g.with_bpm_at(bpm, anchor));
        }
        if self.is_empty() {
            return self.clone();
        }
        let bpm = bpm.clamp(BPM_RANGE.0, BPM_RANGE.1);
        let i = self.section(anchor);
        let mut m = self.markers.clone();
        if i + 1 >= m.len() {
            let b = self.beat_at(anchor);
            m[i].time = anchor - (b - m[i].beat as f64) * 60.0 / bpm;
            m[i].bpm = bpm;
        } else {
            m[i].time = m[i + 1].time - (m[i + 1].beat - m[i].beat) as f64 * 60.0 / bpm;
        }
        self.checked(m, i)
    }

    /// Change the tempo of the section around `anchor` by `delta` BPM.
    pub fn adjust_bpm(&self, delta: f64, anchor: f64) -> Self {
        if let (false, Some(g)) = (self.is_variable(), self.as_constant()) {
            return Self::from_grid(g.adjust_bpm(delta, anchor));
        }
        let bpm = ((self.bpm_at(anchor) + delta) * 1000.0).round() / 1000.0;
        self.with_bpm_at(bpm, anchor)
    }

    /// Double the tempo of the section around `pos` (later markers keep
    /// their place in the music; their beat numbers move on).
    pub fn doubled_at(&self, pos: f64) -> Self {
        self.rescaled_at(pos, true)
    }

    /// Halve the tempo of the section around `pos`.
    pub fn halved_at(&self, pos: f64) -> Self {
        self.rescaled_at(pos, false)
    }

    fn rescaled_at(&self, pos: f64, double: bool) -> Self {
        if let (false, Some(g)) = (self.is_variable(), self.as_constant()) {
            return Self::from_grid(if double { g.doubled() } else { g.halved() });
        }
        if self.is_empty() {
            return self.clone();
        }
        let i = self.section(pos);
        let mut m = self.markers.clone();
        if i + 1 >= m.len() {
            m[i].bpm = if double {
                (m[i].bpm * 2.0).min(BPM_RANGE.1)
            } else {
                (m[i].bpm / 2.0).max(BPM_RANGE.0)
            };
        } else {
            let n = m[i + 1].beat - m[i].beat;
            let new_n = if double { n * 2 } else { (n / 2).max(1) };
            for x in m.iter_mut().skip(i + 1) {
                x.beat += new_n - n;
            }
        }
        Self::from_markers(m)
    }

    /// Add a marker on the beat nearest to `pos` (the grid itself does not
    /// change; later edits then act on the new section).
    pub fn with_marker_at(&self, pos: f64) -> Self {
        if self.is_empty() {
            return self.clone();
        }
        let mut k = self.beat_at(pos).round() as i64;
        // Never before the start of the track.
        while self.time_at(k as f64) < 0.0 {
            k += 1;
        }
        if self.markers.iter().any(|m| m.beat == k) {
            return self.clone();
        }
        let t = self.time_at(k as f64);
        let mut m = self.markers.clone();
        m.push(GridMarker {
            time: t,
            beat: k,
            bpm: self.bpm_at(t + 1e-6),
        });
        let out = Self::from_markers(m);
        if out.markers.len() > self.markers.len() {
            out
        } else {
            self.clone()
        }
    }

    /// Remove the marker nearest to `pos` (`None` if only one is left).
    pub fn without_marker_near(&self, pos: f64) -> Option<Self> {
        if self.markers.len() < 2 {
            return None;
        }
        let i = (0..self.markers.len()).min_by(|a, b| {
            (self.markers[*a].time - pos)
                .abs()
                .total_cmp(&(self.markers[*b].time - pos).abs())
        })?;
        let mut m = self.markers.clone();
        let last = i + 1 == m.len();
        let removed = m.remove(i);
        if last {
            // The new last section keeps the tempo it had.
            if let Some(l) = m.last_mut() {
                l.bpm = self.bps(i - 1) * 60.0;
            }
        }
        let _ = removed;
        Some(Self::from_markers(m))
    }

    /// One constant grid with the mean tempo, anchored at the first marker.
    pub fn simplified(&self) -> Self {
        let Some(first) = self.markers.first() else {
            return self.clone();
        };
        let bpm = self.main_bpm();
        Self::constant(bpm, first.time - first.beat as f64 * 60.0 / bpm)
    }
}

/// Iterator over the whole beats of a time range (no allocation).
pub struct Beats<'a> {
    grid: &'a BeatGrid,
    k: i64,
    end: i64,
}

impl Iterator for Beats<'_> {
    type Item = (f64, i64);

    fn next(&mut self) -> Option<(f64, i64)> {
        if self.k > self.end {
            return None;
        }
        let k = self.k;
        self.k += 1;
        Some((self.grid.time_at(k as f64), k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 120 BPM, then 124 BPM from beat 32 (16 s), then 118 from beat 96.
    fn three() -> BeatGrid {
        BeatGrid::from_markers(vec![
            GridMarker {
                time: 0.5,
                beat: 0,
                bpm: 120.0,
            },
            GridMarker {
                time: 16.5,
                beat: 32,
                bpm: 124.0,
            },
            GridMarker {
                time: 16.5 + 64.0 * 60.0 / 124.0,
                beat: 96,
                bpm: 118.0,
            },
        ])
    }

    #[test]
    fn beat_and_time_are_inverse() {
        let g = three();
        let mut t = -3.0;
        while t < 120.0 {
            let back = g.time_at(g.beat_at(t));
            assert!((back - t).abs() < 1e-6, "{t} -> {back}");
            t += 0.0137;
        }
        for k in -10..300 {
            let b = k as f64 * 0.25;
            assert!((g.beat_at(g.time_at(b)) - b).abs() < 1e-9);
        }
    }

    #[test]
    fn continuous_at_markers() {
        let g = three();
        for m in &g.markers {
            let e = 1e-7;
            let before = g.beat_at(m.time - e);
            let after = g.beat_at(m.time + e);
            assert!((after - before).abs() < 1e-5, "jump at {}", m.time);
            assert!((g.beat_at(m.time) - m.beat as f64).abs() < 1e-9);
        }
        assert!((g.bpm_at(10.0) - 120.0).abs() < 1e-9);
        assert!((g.bpm_at(20.0) - 124.0).abs() < 1e-9);
        assert!((g.bpm_at(200.0) - 118.0).abs() < 1e-9);
        let (lo, hi) = g.bpm_range();
        assert!((lo - 118.0).abs() < 1e-9 && (hi - 124.0).abs() < 1e-9);
        assert!(g.is_variable());
    }

    #[test]
    fn one_marker_is_exactly_the_constant_grid() {
        for (bpm, off) in [(124.0, 0.37), (87.5, 3.1), (174.0, -0.2)] {
            let c = Grid::new(bpm, off);
            let g = BeatGrid::constant(bpm, off);
            assert!(!g.is_variable());
            for t in [0.0, 0.5, 12.25, 100.0, 333.3] {
                assert!((g.beat_at(t) - c.beat_index(t)).abs() < 1e-12);
                assert!((g.nearest_beat_time(t) - c.beat_pos(c.nearest_beat(t))).abs() < 1e-12);
            }
            assert!((g.first_downbeat() - c.offset).abs() < 1e-12);
            assert_eq!(g.main_bpm(), bpm);
            // Edits are those of the constant grid.
            let p = 41.3;
            assert_eq!(g.beat_here(p), BeatGrid::from_grid(c.beat_here(p)));
            assert_eq!(g.downbeat_here(p), BeatGrid::from_grid(c.downbeat_here(p)));
            assert_eq!(g.nudged(p, 0.004), BeatGrid::from_grid(c.nudge_ms(4.0)));
            assert_eq!(
                g.adjust_bpm(0.01, p),
                BeatGrid::from_grid(c.adjust_bpm(0.01, p))
            );
            assert_eq!(g.doubled_at(p), BeatGrid::from_grid(c.doubled()));
            assert_eq!(g.halved_at(p), BeatGrid::from_grid(c.halved()));
        }
    }

    #[test]
    fn bars_and_beat_iterator() {
        let g = three();
        // Bar starts are beats with index % 4 == 0.
        let t = 17.0; // beat 32 + 0.5·124/60
        let bar = g.bar_start_at(t);
        assert!((g.beat_at(bar) - 32.0).abs() < 1e-9);
        let next = g.next_bar_start(t);
        assert!((g.beat_at(next) - 36.0).abs() < 1e-9);
        let beats: Vec<(f64, i64)> = g.beats_in(15.0, 18.0).collect();
        let ks: Vec<i64> = beats.iter().map(|b| b.1).collect();
        assert_eq!(ks, (29..=35).collect::<Vec<_>>());
        for (t, k) in beats {
            assert!((g.beat_at(t) - k as f64).abs() < 1e-9);
        }
        assert_eq!(g.beats_in(5.0, 4.0).count(), 0);
        assert_eq!(BeatGrid::default().beats_in(0.0, 10.0).count(), 0);
    }

    #[test]
    fn section_edits_keep_later_markers_in_place() {
        let g = three();
        let later = g.markers[2].time;
        // Faster middle section: its start marker moves, the next stays.
        let e = g.with_bpm_at(125.0, 30.0);
        assert!((e.markers[2].time - later).abs() < 1e-12);
        assert!((e.bpm_at(30.0) - 125.0).abs() < 1e-9);
        // Nudge: the beat at the position moves by exactly the amount.
        let p = 40.0;
        let k = g.beat_at(p).round();
        let n = g.nudged(p, 0.003);
        assert!((n.time_at(k) - g.time_at(k) - 0.003).abs() < 1e-9);
        assert!((n.markers[2].time - later).abs() < 1e-12);
        // Beat here / downbeat here.
        let b = g.beat_here(40.01);
        assert!((b.nearest_beat_time(40.01) - 40.01).abs() < 1e-9);
        let d = g.downbeat_here(40.01);
        assert_eq!((d.beat_at(40.01).round() as i64).rem_euclid(4), 0);
        // Doubling the middle section: twice the beats in it, the last
        // marker keeps its time.
        let dd = g.doubled_at(30.0);
        assert_eq!(dd.markers[2].beat - dd.markers[1].beat, 128);
        assert!((dd.markers[2].time - later).abs() < 1e-12);
        assert!((dd.bpm_at(30.0) - 248.0).abs() < 1e-6);
    }

    #[test]
    fn add_remove_simplify_markers() {
        let c = BeatGrid::constant(120.0, 0.0);
        // Not before 0 s.
        let early = BeatGrid::constant(120.0, 1.6).with_marker_at(-1.0);
        assert_eq!(early.markers.len(), 2);
        assert!(
            early.markers.iter().all(|m| m.time >= 0.0),
            "{:?}",
            early.markers
        );
        // The main tempo is what the track mostly plays at (a short first
        // section at 130 BPM does not count much).
        let g = BeatGrid::constant(120.0, 0.3)
            .with_marker_at(0.8)
            .with_bpm_at(130.0, 0.5);
        assert!(g.is_variable());
        assert!(
            (g.main_bpm_over(300.0) - 120.0).abs() < 0.1,
            "{}",
            g.main_bpm_over(300.0)
        );
        let one = c.with_marker_at(10.2);
        assert_eq!(one.markers.len(), 2);
        assert!(
            (one.markers[1].time - 10.0).abs() < 1e-9,
            "on the nearest beat"
        );
        // Same beats as before.
        for t in [3.0, 10.0, 30.7] {
            assert!((one.beat_at(t) - c.beat_at(t)).abs() < 1e-9);
        }
        let back = one.without_marker_near(10.0).unwrap();
        assert!(!back.is_variable());
        assert!((back.beat_at(30.0) - c.beat_at(30.0)).abs() < 1e-9);
        assert!(c.without_marker_near(1.0).is_none());
        let s = three().simplified();
        assert!(!s.is_variable());
        assert!((s.main_bpm() - three().main_bpm()).abs() < 1e-9);
        assert_eq!(three().prev_marker(20.0), Some(16.5));
        assert_eq!(three().next_marker(16.5), Some(three().markers[2].time));
    }

    #[test]
    fn tempo_points_like_rekordbox() {
        // 120 BPM from 0.2 s (bar beat 1), 124 BPM from beat 32.
        let t2 = 0.2 + 32.0 * 0.5 + 0.002; // a little off, as stored
        let g = BeatGrid::from_tempo_points(&[(0.2, 120.0, Some(1)), (t2, 124.0, Some(1))]);
        assert_eq!(g.markers.len(), 2);
        assert_eq!(g.markers[1].beat - g.markers[0].beat, 32);
        assert!((g.bpm_at(30.0) - 124.0).abs() < 1e-9);
        // Bar position 3 at the first point.
        let g = BeatGrid::from_tempo_points(&[(0.2, 120.0, Some(3))]);
        assert_eq!((g.beat_at(0.2).round() as i64).rem_euclid(4), 2);
    }
}
