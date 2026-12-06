//! Live inputs on the GUI side: the beat tracker thread.
//!
//! Nothing here runs in the audio callbacks. The input callback writes its
//! frames into a ring of atomics (`Shared::live_bus`); this thread follows
//! the ring of every live deck, feeds [`core_audio::live_beat::LiveBeat`] and
//! publishes the tempo (`live_bpm`, `live_phase`, `live_conf`). When tempo or
//! phase moved noticeably it sends a new constant beatgrid to the engine, so
//! the live deck works like a track deck for SYNC (it can lead, nothing can
//! make it follow) and for beat-synced effects.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_audio::live_beat::LiveBeat;
use core_audio::{Command, Controller, LIVE_TRACK_ID, NUM_DECKS};

/// Analysis interval.
const ANALYZE_EVERY: Duration = Duration::from_millis(400);
/// Tempo change (BPM) that is worth a new grid.
const BPM_STEP: f32 = 0.03;
/// Phase change (seconds) that is worth a new grid.
const PHASE_STEP: f64 = 0.004;

/// Decide whether a new grid has to be sent.
///
/// `sent`: (bpm, grid offset in seconds) of the grid the engine has,
/// `now`: the new estimate. Phase differences are taken modulo the beat
/// length (a shift by a whole beat is no shift).
pub fn needs_new_grid(sent: Option<(f32, f64)>, now: (f32, f64)) -> bool {
    let Some((bpm, off)) = sent else {
        return true;
    };
    if (bpm - now.0).abs() > BPM_STEP {
        return true;
    }
    let period = 60.0 / now.0 as f64;
    let mut d = (now.1 - off).rem_euclid(period);
    if d > period / 2.0 {
        d -= period;
    }
    d.abs() > PHASE_STEP
}

/// Grid offset (time of a beat, seconds) for a tempo result.
///
/// `now_s`: input time of the newest analysed frame, `phase`: position in
/// the beat at that moment (0..1).
pub fn grid_offset(now_s: f64, bpm: f32, phase: f32) -> f64 {
    let period = 60.0 / bpm as f64;
    (now_s - phase as f64 * period).rem_euclid(period)
}

struct Track {
    bt: LiveBeat,
    rate: u32,
    cursor: u64,
    last: Instant,
    sent: Option<(f32, f64)>,
    smooth: f32,
}

/// The running tracker thread.
pub struct LiveBeatThread {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl LiveBeatThread {
    /// Start the thread.
    pub fn start(ctl: Controller) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let join = std::thread::Builder::new()
            .name("cratedeck-live-beat".into())
            .spawn(move || run(ctl, s))
            .ok();
        Self { stop, join }
    }
}

impl Drop for LiveBeatThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn run(ctl: Controller, stop: Arc<AtomicBool>) {
    let sh = ctl.shared.clone();
    let mut tracks: Vec<Option<Track>> = (0..NUM_DECKS).map(|_| None).collect();
    let mut buf: Vec<f32> = Vec::with_capacity(8192);
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(20));
        let rate = sh.live.rate.get();
        for (d, slot) in tracks.iter_mut().enumerate() {
            let p = &sh.decks[d];
            if !p.live.get() || rate == 0 {
                if slot.take().is_some() {
                    p.live_bpm.set(0.0);
                    p.live_conf.set(0.0);
                }
                continue;
            }
            let bus = &sh.live_bus[d];
            let t = slot.get_or_insert_with(|| Track {
                bt: LiveBeat::new(rate),
                rate,
                cursor: bus.written(),
                last: Instant::now(),
                sent: None,
                smooth: 0.0,
            });
            if t.rate != rate {
                *t = Track {
                    bt: LiveBeat::new(rate),
                    rate,
                    cursor: bus.written(),
                    last: Instant::now(),
                    sent: None,
                    smooth: 0.0,
                };
            }
            buf.clear();
            let end = bus.written();
            let from = bus.read_mono(t.cursor, end, &mut buf);
            if from > t.cursor {
                // Fell behind (e.g. the machine stalled): start over.
                t.bt.reset();
            }
            t.bt.push(&buf);
            t.cursor = end;
            if t.last.elapsed() < ANALYZE_EVERY {
                continue;
            }
            t.last = Instant::now();
            match t.bt.analyze() {
                Some(r) if r.confidence > 0.2 => {
                    // Smooth the displayed / used tempo a little.
                    t.smooth = if t.smooth > 0.0 && (t.smooth - r.bpm).abs() < 3.0 {
                        t.smooth + (r.bpm - t.smooth) * 0.5
                    } else {
                        r.bpm
                    };
                    p.live_bpm.set(t.smooth);
                    p.live_conf.set(r.confidence);
                    p.live_phase.set(r.phase);
                    let now_s = t.cursor as f64 / rate as f64;
                    let off = grid_offset(now_s, t.smooth, r.phase);
                    if needs_new_grid(t.sent, (t.smooth, off)) {
                        let grid = analysis::grid::BeatGrid::constant(t.smooth as f64, off);
                        if ctl.send(Command::SetBeatgrid {
                            deck: d,
                            track_id: LIVE_TRACK_ID,
                            grid: Arc::new(grid),
                        }) {
                            t.sent = Some((t.smooth, off));
                        }
                    }
                }
                _ => {
                    p.live_conf.set(0.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_is_only_resent_for_real_changes() {
        let a = (124.0f32, 0.1f64);
        assert!(needs_new_grid(None, a));
        assert!(!needs_new_grid(Some(a), (124.01, 0.101)));
        assert!(needs_new_grid(Some(a), (124.2, 0.1)));
        assert!(needs_new_grid(Some(a), (124.0, 0.12)));
        // A whole beat later is the same grid.
        let period = 60.0 / 124.0;
        assert!(!needs_new_grid(Some(a), (124.0, 0.1 + period)));
        assert!(!needs_new_grid(Some(a), (124.0, 0.1 - period + 0.001)));
    }

    #[test]
    fn offset_points_at_the_last_beat() {
        // 120 BPM, 3.2 s of audio, phase 0.2: the last beat was 0.1 s ago.
        let off = grid_offset(3.2, 120.0, 0.2);
        assert!((off - 0.1).abs() < 1e-6, "{off}");
    }
}
