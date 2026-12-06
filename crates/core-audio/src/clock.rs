//! The master clock of CrateDeck for sharing tempo and bars with other
//! programs and devices (MIDI Clock, Ableton Link).
//!
//! **Real-time side:** once per audio callback the engine writes a
//! [`ClockSnapshot`] – the beat of the sync master at the start of the
//! buffer, its effective tempo, the time of the callback – into a
//! [`ClockShared`] (atomics, a version counter, no lock, no allocation).
//!
//! **Everything else is pure logic** on those snapshots, in this module and
//! testable without audio: [`Planner`] turns a stream of snapshots into MIDI
//! Clock events with exact times (24 pulses per quarter note, Start on the
//! next bar, Stop, optional Song Position Pointer, latency compensation);
//! the functions at the end convert between deck positions and beats of a
//! shared timeline (Link) and choose who sets the tempo.

use std::sync::atomic::{AtomicU64, Ordering};

/// MIDI Clock pulses per quarter note.
pub const PPQN: u32 = 24;

/// What the audio callback knows about the sync master.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClockSnapshot {
    /// Time of the callback in nanoseconds since the engine's epoch.
    pub host_ns: u64,
    /// Beat of the master at the start of the buffer (0 = its first
    /// downbeat; fractional).
    pub beat: f64,
    /// Effective tempo in BPM (grid tempo at this place × playback speed).
    pub bpm: f64,
    /// A master plays.
    pub playing: bool,
    /// Frames in the buffer.
    pub frames: u32,
    /// Deck the clock comes from, plus one (0 = none).
    pub deck: u8,
}

/// Lock-free hand-over of the newest snapshot (seqlock: the version is odd
/// while the writer works).
#[derive(Debug, Default)]
pub struct ClockShared {
    version: AtomicU64,
    host_ns: AtomicU64,
    beat: AtomicU64,
    bpm: AtomicU64,
    flags: AtomicU64,
}

impl ClockShared {
    /// Write a snapshot (audio thread; single writer).
    pub fn write(&self, s: &ClockSnapshot) {
        let v = self.version.load(Ordering::Relaxed);
        self.version.store(v.wrapping_add(1), Ordering::Release);
        self.host_ns.store(s.host_ns, Ordering::Relaxed);
        self.beat.store(s.beat.to_bits(), Ordering::Relaxed);
        self.bpm.store(s.bpm.to_bits(), Ordering::Relaxed);
        self.flags.store(
            u64::from(s.playing) | (u64::from(s.frames) << 1) | (u64::from(s.deck) << 40),
            Ordering::Relaxed,
        );
        self.version.store(v.wrapping_add(2), Ordering::Release);
    }

    /// The newest complete snapshot and its version (`None` while the
    /// writer is in the middle of it or nothing was written).
    pub fn read(&self) -> Option<(u64, ClockSnapshot)> {
        for _ in 0..4 {
            let v1 = self.version.load(Ordering::Acquire);
            if v1 == 0 || v1 % 2 == 1 {
                continue;
            }
            let s = ClockSnapshot {
                host_ns: self.host_ns.load(Ordering::Relaxed),
                beat: f64::from_bits(self.beat.load(Ordering::Relaxed)),
                bpm: f64::from_bits(self.bpm.load(Ordering::Relaxed)),
                playing: self.flags.load(Ordering::Relaxed) & 1 == 1,
                frames: ((self.flags.load(Ordering::Relaxed) >> 1) & 0xFFFF_FFFF) as u32,
                deck: (self.flags.load(Ordering::Relaxed) >> 40) as u8,
            };
            if self.version.load(Ordering::Acquire) == v1 {
                return Some((v1, s));
            }
        }
        None
    }
}

/// A MIDI Clock message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    /// `F8`.
    Clock,
    /// `FA`.
    Start,
    /// `FC`.
    Stop,
    /// `F2 lsb msb`: position in sixteenth notes.
    SongPosition(u16),
}

impl Msg {
    /// The bytes to send.
    pub fn bytes(self) -> Vec<u8> {
        match self {
            Msg::Clock => vec![0xF8],
            Msg::Start => vec![0xFA],
            Msg::Stop => vec![0xFC],
            Msg::SongPosition(p) => vec![0xF2, (p & 0x7F) as u8, ((p >> 7) & 0x7F) as u8],
        }
    }
}

/// Time (ns) at which the master reaches `beat`, from a snapshot, as a line
/// through (host time, beat) with the snapshot's tempo.
pub fn time_of_beat(s: &ClockSnapshot, beat: f64) -> f64 {
    s.host_ns as f64 + (beat - s.beat) * 60.0e9 / s.bpm
}

/// The ticks (index = beats × 24) whose time falls into `[t0, t1)`, for a
/// steady tempo described by `s`, shifted by `latency_ns` (also negative).
pub fn ticks_in_window(s: &ClockSnapshot, latency_ns: i64, t0: f64, t1: f64) -> Vec<(i64, f64)> {
    if s.bpm <= 0.0 {
        return Vec::new();
    }
    let ppq = f64::from(PPQN);
    let beat_at = |t: f64| s.beat + (t - latency_ns as f64 - s.host_ns as f64) * s.bpm / 60.0e9;
    let mut k = (beat_at(t0) * ppq).ceil() as i64;
    let mut out = Vec::new();
    loop {
        let t = time_of_beat(s, k as f64 / ppq) + latency_ns as f64;
        if t >= t1 {
            break;
        }
        if t >= t0 {
            out.push((k, t));
        }
        k += 1;
    }
    out
}

/// Turns snapshots into timed MIDI Clock messages.
///
/// Feed every new snapshot to [`Planner::update`], ask for the events up to
/// a time with [`Planner::events_until`]. Ticks keep their phase when the
/// tempo changes (the next tick is the next multiple of 1/24 beat on the
/// *new* line) and never go back in time.
#[derive(Debug, Clone)]
pub struct Planner {
    latency_ns: i64,
    song_position: bool,
    quantum: f64,
    line: Option<ClockSnapshot>,
    running: bool,
    next_tick: i64,
    start_tick: Option<i64>,
    last_time: f64,
    stop_at: Option<f64>,
    /// Tempo change per second between the last two snapshots (BPM/s), so
    /// a ramp is followed by a curve instead of a line per buffer.
    slope: f64,
}

/// Time (ns) at which the beat `beat` is reached when the tempo changes by
/// `slope` BPM per second from the snapshot on.
fn time_of_beat_curved(s: &ClockSnapshot, slope: f64, beat: f64) -> f64 {
    let db = beat - s.beat;
    let v = s.bpm / 60.0;
    let a = 0.5 * slope / 60.0;
    if a.abs() < 1e-9 {
        return time_of_beat(s, beat);
    }
    let disc = v * v + 4.0 * a * db;
    if disc <= 0.0 {
        return time_of_beat(s, beat);
    }
    s.host_ns as f64 + (-v + disc.sqrt()) / (2.0 * a) * 1.0e9
}

impl Planner {
    /// A planner. `latency_ms` shifts all messages (also negative: a device
    /// that needs a head start); `song_position` sends `F2` before `FA`.
    pub fn new(latency_ms: f64, song_position: bool) -> Self {
        Self {
            latency_ns: (latency_ms * 1.0e6).round() as i64,
            song_position,
            quantum: 4.0,
            line: None,
            running: false,
            next_tick: 0,
            start_tick: None,
            last_time: f64::MIN,
            stop_at: None,
            slope: 0.0,
        }
    }

    /// Change the latency compensation (ms).
    pub fn set_latency_ms(&mut self, ms: f64) {
        self.latency_ns = (ms * 1.0e6).round() as i64;
    }

    /// A new snapshot of the master.
    pub fn update(&mut self, s: ClockSnapshot) {
        let was = self.running || self.start_tick.is_some();
        if s.playing && s.bpm > 0.0 {
            if !was {
                // Playing started: ticks from here, Start on the next bar.
                let ppq = f64::from(PPQN);
                self.next_tick = (s.beat * ppq).ceil() as i64;
                let bar = (s.beat / self.quantum).ceil() * self.quantum;
                self.start_tick = Some((bar * ppq).round() as i64);
                self.stop_at = None;
            }
            self.slope = match self.line {
                Some(p) if s.host_ns > p.host_ns && was => {
                    let k = (s.bpm - p.bpm) / ((s.host_ns - p.host_ns) as f64 / 1.0e9);
                    // A jump (tempo marker) is not a ramp.
                    if k.abs() < 100.0 {
                        k
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            self.line = Some(s);
        } else if was {
            // Stopped (or the master vanished): Stop once, now.
            self.stop_at = Some(s.host_ns as f64 + self.latency_ns as f64);
            self.running = false;
            self.start_tick = None;
            self.line = None;
        }
    }

    /// Messages due before `until_ns`, in order, each with its time (ns).
    pub fn events_until(&mut self, until_ns: f64) -> Vec<(f64, Msg)> {
        let mut out = Vec::new();
        if let Some(t) = self.stop_at {
            if t < until_ns {
                out.push((t, Msg::Stop));
                self.stop_at = None;
            }
        }
        let Some(s) = self.line else { return out };
        let ppq = f64::from(PPQN);
        loop {
            let t = (time_of_beat_curved(&s, self.slope, self.next_tick as f64 / ppq)
                + self.latency_ns as f64)
                .max(self.last_time);
            if t >= until_ns {
                break;
            }
            if self.start_tick == Some(self.next_tick) {
                if self.song_position {
                    // Position of this bar in sixteenth notes (4 per beat).
                    let sixteenths = ((self.next_tick as f64 / ppq) * 4.0).round() as i64;
                    out.push((t, Msg::SongPosition(sixteenths.rem_euclid(16384) as u16)));
                }
                out.push((t, Msg::Start));
                self.start_tick = None;
                self.running = true;
            }
            out.push((t, Msg::Clock));
            self.last_time = t;
            self.next_tick += 1;
        }
        out
    }
}

// ----- shared timeline (Link) --------------------------------------------

/// Beat of a shared timeline for a deck position: the master's beat at the
/// start of the buffer plus what the position is ahead, at `bpm`.
pub fn shared_beat(snapshot_beat: f64, ahead_secs: f64, bpm: f64) -> f64 {
    snapshot_beat + ahead_secs * bpm / 60.0
}

/// Phase of a beat inside a quantum (0..quantum).
pub fn phase_in_quantum(beat: f64, quantum: f64) -> f64 {
    beat.rem_euclid(quantum.max(f64::MIN_POSITIVE))
}

/// Shortest signed distance in beats from phase `from` to phase `to` inside
/// a quantum (−quantum/2 … +quantum/2).
pub fn phase_error(from: f64, to: f64, quantum: f64) -> f64 {
    let d = (to - from).rem_euclid(quantum);
    if d > quantum / 2.0 {
        d - quantum
    } else {
        d
    }
}

/// Who sets the tempo of the shared session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// CrateDeck's sync master sets tempo and phase.
    Leading,
    /// CrateDeck follows the session.
    Following,
}

/// Choose the role. A deck that plays as sync master leads only after the
/// user did something (changed the tempo, started the master); joining a
/// running session never takes it over.
pub fn choose_role(
    master_plays: bool,
    link_as_master: bool,
    session_has_peers: bool,
    user_acted: bool,
) -> Role {
    if link_as_master || !master_plays {
        return Role::Following;
    }
    if session_has_peers && !user_acted {
        return Role::Following;
    }
    Role::Leading
}

/// One step of smoothing a tempo towards a target: at most `max_bpm_per_s`
/// change per second, so followers run after it without jumps.
pub fn smooth_tempo(current: f64, target: f64, dt_secs: f64, max_bpm_per_s: f64) -> f64 {
    let step = max_bpm_per_s * dt_secs;
    current + (target - current).clamp(-step, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: f64 = 1.0e6;

    fn snap(host_ms: f64, beat: f64, bpm: f64) -> ClockSnapshot {
        ClockSnapshot {
            host_ns: (host_ms * MS) as u64,
            beat,
            bpm,
            playing: true,
            frames: 256,
            deck: 1,
        }
    }

    #[test]
    fn ticks_at_120_bpm_are_20_833_ms_apart() {
        let s = snap(1000.0, 0.0, 120.0);
        let t = ticks_in_window(&s, 0, 1000.0 * MS, 1200.0 * MS);
        assert_eq!(t.len(), 10, "200 ms hold 9.6 ticks, 10 start inside");
        for w in t.windows(2) {
            assert!(((w[1].1 - w[0].1) / MS - 20.8333).abs() < 1e-3);
        }
        assert_eq!(t[0].0, 0);
        // Every beat has 24 ticks: tick 24 is beat 1, 0.5 s later.
        let t = ticks_in_window(&s, 0, 1400.0 * MS, 1600.0 * MS);
        assert!(t
            .iter()
            .any(|(k, time)| *k == 24 && (time - 1500.0 * MS).abs() < 1.0));
    }

    #[test]
    fn windows_do_not_lose_or_double_ticks() {
        let s = snap(0.0, 0.3, 127.0);
        let all = ticks_in_window(&s, 0, 0.0, 500.0 * MS);
        let mut parts = Vec::new();
        for i in 0..50 {
            parts.extend(ticks_in_window(
                &s,
                0,
                f64::from(i) * 10.0 * MS,
                f64::from(i + 1) * 10.0 * MS,
            ));
        }
        assert_eq!(all, parts);
    }

    #[test]
    fn latency_shifts_every_tick() {
        let s = snap(0.0, 0.0, 120.0);
        let a = ticks_in_window(&s, 0, 0.0, 100.0 * MS);
        let b = ticks_in_window(&s, 15_000_000, 0.0, 200.0 * MS);
        let c = ticks_in_window(&s, -15_000_000, -50.0 * MS, 200.0 * MS);
        let find = |v: &[(i64, f64)], k| v.iter().find(|x| x.0 == k).unwrap().1;
        assert!((find(&b, 3) - find(&a, 3) - 15.0 * MS).abs() < 1.0);
        assert!((find(&c, 3) - find(&a, 3) + 15.0 * MS).abs() < 1.0);
    }

    fn run(p: &mut Planner, until_ms: f64) -> Vec<(f64, Msg)> {
        p.events_until(until_ms * MS)
    }

    #[test]
    fn start_comes_on_the_next_bar_and_clocks_run_before() {
        let mut p = Planner::new(0.0, false);
        // Master starts playing at beat 5.3, 120 BPM: next bar is beat 8.
        p.update(snap(0.0, 5.3, 120.0));
        let ev = run(&mut p, 2000.0);
        let start = ev.iter().find(|e| e.1 == Msg::Start).expect("start");
        // 2.7 beats at 120 BPM = 1350 ms.
        assert!((start.0 / MS - 1350.0).abs() < 0.01, "{}", start.0 / MS);
        let clocks_before = ev
            .iter()
            .take_while(|e| e.1 != Msg::Start)
            .filter(|e| e.1 == Msg::Clock)
            .count();
        assert!(
            clocks_before > 50,
            "clock runs before the start: {clocks_before}"
        );
        // The first clock after the start is on the bar, then 24 per beat.
        let after: Vec<f64> = ev
            .iter()
            .skip_while(|e| e.1 != Msg::Start)
            .filter(|e| e.1 == Msg::Clock)
            .map(|e| e.0)
            .collect();
        assert!((after[0] - start.0).abs() < 1.0);
        assert!(((after[24] - after[0]) / MS - 500.0).abs() < 0.01);
        // Only one Start.
        assert_eq!(ev.iter().filter(|e| e.1 == Msg::Start).count(), 1);
    }

    #[test]
    fn start_on_a_bar_is_immediate_and_song_position_comes_first() {
        let mut p = Planner::new(0.0, true);
        p.update(snap(0.0, 8.0, 120.0));
        let ev = run(&mut p, 100.0);
        assert_eq!(ev[0].1, Msg::SongPosition(32), "bar 8 = 32 sixteenths");
        assert_eq!(ev[1].1, Msg::Start);
        assert_eq!(ev[2].1, Msg::Clock);
        assert_eq!(Msg::SongPosition(32).bytes(), vec![0xF2, 32, 0]);
        assert_eq!(Msg::SongPosition(200).bytes(), vec![0xF2, 72, 1]);
    }

    #[test]
    fn stop_and_start_again() {
        let mut p = Planner::new(0.0, false);
        p.update(snap(0.0, 0.0, 120.0));
        let _ = run(&mut p, 600.0);
        let mut s = snap(600.0, 1.2, 120.0);
        s.playing = false;
        p.update(s);
        let ev = run(&mut p, 700.0);
        assert_eq!(ev.iter().filter(|e| e.1 == Msg::Stop).count(), 1);
        assert!(ev.iter().all(|e| e.1 != Msg::Clock), "no clocks after stop");
        assert!(run(&mut p, 800.0).is_empty(), "silent while stopped");
        // Plays again at beat 9.5 (bar 12): Start comes at beat 12.
        p.update(snap(2000.0, 9.5, 120.0));
        let ev = run(&mut p, 3600.0);
        let start = ev.iter().find(|e| e.1 == Msg::Start).unwrap();
        assert!((start.0 / MS - (2000.0 + 2.5 * 500.0)).abs() < 0.01);
    }

    /// Snapshots every 10 ms along a tempo ramp; the planner's clock ticks
    /// fall where the integrated beat reaches k/24 (no phase error).
    fn follow(bpm_at: impl Fn(f64) -> f64) -> f64 {
        let mut p = Planner::new(0.0, false);
        let (mut beat, mut t_ms) = (0.0f64, 0.0f64);
        let _ = &mut beat;
        let mut ticks: Vec<f64> = Vec::new();
        // Exact integration of the beat in 0.1 ms steps (midpoint rule).
        let mut exact: Vec<(f64, f64)> = vec![(0.0, 0.0)];
        let mut tt = 0.0;
        while tt < 2000.0 {
            let b = exact.last().unwrap().1 + bpm_at(tt + 0.05) / 60.0 * 0.0001;
            tt += 0.1;
            exact.push((tt, b));
        }
        while t_ms < 1900.0 {
            let bpm = bpm_at(t_ms);
            p.update(snap(t_ms, beat, bpm));
            for (t, m) in p.events_until((t_ms + 10.0) * MS) {
                if m == Msg::Clock {
                    ticks.push(t / MS);
                }
            }
            t_ms += 10.0;
            // The next snapshot carries the exact beat (the engine knows it).
            beat = exact[(t_ms / 0.1).round() as usize].1;
        }
        // The k-th tick must be where the exact beat is k/24.
        let mut worst: f64 = 0.0;
        for (k, t) in ticks.iter().enumerate().skip(1) {
            let want_beat = k as f64 / 24.0;
            let i = exact.iter().position(|e| e.1 >= want_beat).unwrap();
            worst = worst.max((exact[i].0 - t).abs());
        }
        worst
    }

    #[test]
    fn a_tempo_ramp_gives_no_phase_error() {
        // 120 → 140 BPM over two seconds: error far below 1 ms.
        let worst = follow(|t| 120.0 + 20.0 * t / 2000.0);
        assert!(worst < 0.3, "worst error {worst} ms");
    }

    #[test]
    fn a_tempo_marker_in_the_track_is_followed() {
        // 120 BPM, then 100 BPM from 800 ms on.
        let worst = follow(|t| if t < 800.0 { 120.0 } else { 100.0 });
        assert!(worst < 1.0, "worst error {worst} ms");
    }

    #[test]
    fn the_planner_never_sends_backwards_in_time() {
        let mut p = Planner::new(0.0, false);
        p.update(snap(0.0, 0.0, 120.0));
        let mut last = f64::MIN;
        for i in 1..60 {
            // Jittery snapshots: the beat is sometimes a little behind.
            let jitter = if i % 3 == 0 { -0.02 } else { 0.0 };
            p.update(snap(
                f64::from(i) * 10.0,
                f64::from(i) * 0.02 + jitter,
                120.0,
            ));
            for (t, _) in p.events_until((f64::from(i) * 10.0 + 10.0) * MS) {
                assert!(t >= last, "{t} < {last}");
                last = t;
            }
        }
    }

    #[test]
    fn the_snapshot_survives_the_hand_over() {
        let sh = ClockShared::default();
        assert!(sh.read().is_none());
        let s = snap(12.5, 3.25, 127.5);
        sh.write(&s);
        let (v, got) = sh.read().unwrap();
        assert_eq!(got, s);
        sh.write(&snap(13.0, 3.5, 128.0));
        assert!(sh.read().unwrap().0 > v);
    }

    #[test]
    fn shared_timeline_helpers() {
        assert!((shared_beat(8.0, 0.5, 120.0) - 9.0).abs() < 1e-9);
        assert!((phase_in_quantum(9.0, 4.0) - 1.0).abs() < 1e-9);
        assert!((phase_in_quantum(-1.0, 4.0) - 3.0).abs() < 1e-9);
        assert!(
            (phase_error(3.9, 0.1, 4.0) - 0.2).abs() < 1e-9,
            "wraps round the bar"
        );
        assert!((phase_error(0.1, 3.9, 4.0) + 0.2).abs() < 1e-9);
        assert!((smooth_tempo(120.0, 130.0, 0.1, 20.0) - 122.0).abs() < 1e-9);
        assert!((smooth_tempo(120.0, 121.0, 0.1, 20.0) - 121.0).abs() < 1e-9);
        assert!((smooth_tempo(120.0, 100.0, 0.1, 20.0) - 118.0).abs() < 1e-9);
    }

    #[test]
    fn roles_never_hijack_a_running_session() {
        use Role::*;
        // Nothing plays or Link is chosen as master: follow.
        assert_eq!(choose_role(false, false, false, false), Following);
        assert_eq!(choose_role(true, true, false, true), Following);
        // A master plays and nobody else is in the session: lead.
        assert_eq!(choose_role(true, false, false, false), Leading);
        // Joining a session with peers: follow until the user acts.
        assert_eq!(choose_role(true, false, true, false), Following);
        assert_eq!(choose_role(true, false, true, true), Leading);
    }
}
