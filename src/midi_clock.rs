//! MIDI Clock out: tempo and bars of the sync master to drum machines and
//! synthesizers.
//!
//! Nothing here runs in the audio callback. The callback only writes
//! "beat, tempo, time" into `Shared::clock` (atomics); this thread reads it,
//! lets [`core_audio::clock::Planner`] work out the exact times of the next
//! messages and sends them: sleeping until shortly before, then waiting
//! actively for the last millisecond.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_audio::clock::{Msg, Planner};
use core_audio::Shared;

/// How far ahead messages are planned (ms). Short, so that a tempo change
/// reaches the next tick quickly.
const LOOKAHEAD_MS: f64 = 8.0;

/// Settings of the clock output.
#[derive(Debug, Clone, PartialEq)]
pub struct ClockConfig {
    /// MIDI output ports.
    pub ports: Vec<String>,
    /// Shift of all messages in ms (also negative), added to the latency
    /// of the audio device so that the clock falls together with what is
    /// heard.
    pub latency_ms: f64,
    /// Latency of the audio device (ms), from the output stream.
    pub device_latency_ms: f64,
    /// Send a Song Position Pointer before Start.
    pub song_position: bool,
}

/// A running clock sender.
pub struct ClockSender {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
    /// Ports that could not be opened (for the settings).
    pub failed: Arc<std::sync::Mutex<Vec<String>>>,
}

/// Sleep until `target`, then wait actively: precise to well under 1 ms
/// where the system timer is coarse (Windows).
fn wait_until(target: Instant) {
    loop {
        let now = Instant::now();
        if now >= target {
            return;
        }
        let left = target - now;
        // Sleep while far away (the system timer may oversleep by a
        // millisecond or two), spin for the last 3 ms.
        if left > Duration::from_micros(4000) {
            std::thread::sleep(left - Duration::from_micros(3000));
        } else {
            std::hint::spin_loop();
        }
    }
}

/// Send planned messages at their times. `send(msg, planned, actual)` is
/// called at the moment of sending (tests measure the difference).
pub fn run_events(
    epoch: Instant,
    events: &[(f64, Msg)],
    mut send: impl FnMut(Msg, Instant, Instant),
) {
    for &(t, m) in events {
        let target = epoch + Duration::from_nanos(t.max(0.0) as u64);
        wait_until(target);
        send(m, target, Instant::now());
    }
}

impl ClockSender {
    /// Start the thread. Ports are opened inside it.
    pub fn start(shared: Arc<Shared>, cfg: ClockConfig) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (st, fl) = (stop.clone(), failed.clone());
        let join = std::thread::Builder::new()
            .name("cratedeck-midi-clock".into())
            .spawn(move || {
                // A higher priority keeps the timing steady under load.
                let _ = thread_priority::set_current_thread_priority(
                    thread_priority::ThreadPriority::Max,
                );
                let mut outs = Vec::new();
                for p in &cfg.ports {
                    match midi::connect_output(p) {
                        Ok(o) => outs.push(o),
                        Err(e) => {
                            tracing::warn!("MIDI Clock: Ausgang {p}: {e}");
                            if let Ok(mut f) = fl.lock() {
                                f.push(p.clone());
                            }
                        }
                    }
                }
                let mut planner =
                    Planner::new(cfg.latency_ms + cfg.device_latency_ms, cfg.song_position);
                let mut last_version = 0;
                let mut was_playing = false;
                while !st.load(Ordering::Relaxed) {
                    if let Some((v, s)) = shared.clock.read() {
                        if v != last_version {
                            last_version = v;
                            was_playing = s.playing;
                            planner.update(s);
                        }
                    }
                    let now = shared.epoch.elapsed().as_nanos() as f64;
                    let events = planner.events_until(now + LOOKAHEAD_MS * 1.0e6);
                    run_events(shared.epoch, &events, |m, _, _| {
                        let b = m.bytes();
                        for o in outs.iter_mut() {
                            o.send(&b);
                        }
                    });
                    std::thread::sleep(Duration::from_micros(500));
                }
                // Leaving while the master plays: tell the devices to stop.
                if was_playing {
                    for o in outs.iter_mut() {
                        o.send(&Msg::Stop.bytes());
                    }
                }
            })
            .ok();
        Self { stop, join, failed }
    }

    /// Stop the thread and wait for it.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for ClockSender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl crate::app::CrateDeckApp {
    /// The clock settings as they should run now (`None` = off).
    fn wanted_clock(&self) -> Option<ClockConfig> {
        let s = &self.cfg.sync;
        (s.clock_enabled && !s.clock_ports.is_empty() && !self.demo_mode).then(|| ClockConfig {
            ports: s.clock_ports.clone(),
            latency_ms: s.clock_latency_ms,
            device_latency_ms: self
                .engine
                .output()
                .map(|o| f64::from(o.latency_ms()))
                .unwrap_or(0.0),
            song_position: s.clock_song_position,
        })
    }

    /// Per frame: start, change or stop the clock sender to match the
    /// settings.
    pub fn clock_tick(&mut self) {
        let want = self.wanted_clock();
        let running = self.clock.as_ref().map(|(_, c)| c.clone());
        // The device latency only changes with a new stream: compare the rest.
        let same = match (&want, &running) {
            (Some(a), Some(b)) => {
                a.ports == b.ports
                    && a.song_position == b.song_position
                    && (a.latency_ms - b.latency_ms).abs() < 1e-9
                    && (a.device_latency_ms - b.device_latency_ms).abs() < 0.5
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.stop_clock();
        if let Some(c) = want {
            let sender = ClockSender::start(self.engine.shared.clone(), c.clone());
            self.clock = Some((sender, c));
        }
    }

    /// Stop the clock sender (Stop goes to the devices if the master played).
    pub fn stop_clock(&mut self) {
        if let Some((s, _)) = self.clock.take() {
            s.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_audio::clock::ClockSnapshot;

    /// The messages go out at their planned times: the difference between
    /// planned and actual time of sending stays small. A loose limit for
    /// loaded CI machines; the measurement for docs/QA.md is
    /// `cargo test --release midi_clock_jitter -- --ignored --nocapture`.
    fn measure(secs: f64) -> (f64, f64, usize) {
        let _ = thread_priority::set_current_thread_priority(thread_priority::ThreadPriority::Max);
        let epoch = Instant::now();
        let mut p = Planner::new(0.0, false);
        let start_ns = 20.0e6;
        p.update(ClockSnapshot {
            host_ns: start_ns as u64,
            beat: 0.0,
            bpm: 120.0,
            playing: true,
            frames: 256,
            deck: 1,
        });
        let events = p.events_until(start_ns + secs * 1.0e9);
        let mut errs: Vec<f64> = Vec::new();
        run_events(epoch, &events, |_, planned, actual| {
            errs.push(actual.duration_since(planned).as_secs_f64() * 1000.0);
        });
        let mean = errs.iter().sum::<f64>() / errs.len() as f64;
        let max = errs.iter().cloned().fold(0.0, f64::max);
        (mean, max, errs.len())
    }

    #[test]
    fn messages_go_out_when_planned() {
        let (mean, max, n) = measure(0.5);
        assert!(n >= 24, "{n} messages in half a second at 120 BPM");
        assert!(mean < 1.0, "mean lateness {mean} ms");
        assert!(max < 15.0, "worst lateness {max} ms (loaded machine?)");
    }

    #[test]
    #[ignore]
    fn midi_clock_jitter() {
        let (mean, max, n) = measure(10.0);
        println!("{n} messages: mean lateness {mean:.3} ms, worst {max:.3} ms");
        assert!(max < 1.0, "jitter over 1 ms: {max}");
    }
}
