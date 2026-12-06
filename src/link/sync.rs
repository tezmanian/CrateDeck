//! The Link adapter: one thread that connects the sync master of CrateDeck
//! with a Link session.
//!
//! Nothing here runs in the audio callback. The callback only writes
//! "beat, tempo, time, deck" into `Shared::clock` (atomics); this thread
//! reads it about every 5 ms, converts the time of the buffer to Link's
//! clock (plus the latency of the audio device and the compensation), and
//!
//! * **leads** – a deck plays without SYNC (or Link is not wanted as master
//!   and nobody else is there): tempo and phase of the session are set from
//!   the master (`set_tempo`, `force_beat_at_time` when alone, otherwise
//!   `request_beat_at_time` so the peers are not thrown off);
//! * **follows** – a deck with SYNC plays while others are in the session, or
//!   "Link as master" is chosen, or no deck plays: the pitch fader of the
//!   master deck is moved so that tempo and phase of the deck follow the
//!   session (the decks synced to it follow the deck, as always).
//!
//! Joining a running session never takes it over: a deck with SYNC follows.
//! The sandbox does not matter: the clock is the real master.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_audio::clock::{choose_role, ClockSnapshot, Role};
use core_audio::{Command, Controller, Shared};

use super::control::{follow_bpm, master_phase_error, out_of_range, pitch_for};
use super::{Link, SessionState};

/// Settings of the Link adapter.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkConfig {
    /// Link is on.
    pub enabled: bool,
    /// Beats of one phase (bar).
    pub quantum: f64,
    /// Share Start and Stop.
    pub start_stop: bool,
    /// Link is the master: decks follow it.
    pub link_as_master: bool,
    /// Latency of the audio device plus the compensation (ms).
    pub latency_ms: f64,
}

impl Default for LinkConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            quantum: 4.0,
            start_stop: false,
            link_as_master: false,
            latency_ms: 0.0,
        }
    }
}

/// What the settings and the top bar show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkStatus {
    /// Link is switched on.
    pub enabled: bool,
    /// Other participants.
    pub peers: u64,
    /// Tempo of the session (BPM).
    pub tempo: f64,
    /// Who sets the tempo right now.
    pub role: Option<Role>,
    /// The session plays.
    pub playing: bool,
    /// The deck cannot reach the session tempo with its pitch range.
    pub out_of_range: bool,
}

/// The running adapter.
pub struct LinkSync {
    cfg: Arc<Mutex<LinkConfig>>,
    status: Arc<Mutex<LinkStatus>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
    link: Arc<Link>,
}

impl LinkSync {
    /// Start the adapter thread (Link stays off until `set_config` enables it).
    pub fn start(shared: Arc<Shared>, ctl: Controller) -> Self {
        let link = Arc::new(Link::new(120.0));
        let cfg = Arc::new(Mutex::new(LinkConfig::default()));
        let status = Arc::new(Mutex::new(LinkStatus::default()));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (l2, c2, s2, st2) = (link.clone(), cfg.clone(), status.clone(), stop.clone());
        let join = std::thread::Builder::new()
            .name("cratedeck-link".into())
            .spawn(move || {
                let _ = thread_priority::set_current_thread_priority(
                    thread_priority::ThreadPriority::Max,
                );
                run(&l2, &shared, &ctl, &c2, &s2, &st2);
            })
            .ok();
        Self {
            cfg,
            status,
            stop,
            join,
            link,
        }
    }

    /// New settings.
    pub fn set_config(&self, c: LinkConfig) {
        if let Ok(mut g) = self.cfg.lock() {
            *g = c;
        }
    }

    /// The state for display.
    pub fn status(&self) -> LinkStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// The Link object (tests).
    #[allow(dead_code)]
    pub fn link(&self) -> &Link {
        &self.link
    }

    /// Stop the thread and switch Link off.
    pub fn stop(mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        self.link.enable(false);
    }
}

impl Drop for LinkSync {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The deck to start when the session starts: the first one with a track.
fn first_loaded(shared: &Shared) -> Option<usize> {
    (0..core_audio::NUM_DECKS).find(|&d| shared.deck_status[d].duration.get() > 0.0)
}

fn run(
    link: &Link,
    shared: &Shared,
    ctl: &Controller,
    cfg: &Mutex<LinkConfig>,
    status: &Mutex<LinkStatus>,
    stop: &std::sync::atomic::AtomicBool,
) {
    // The session states are made before the loop.
    let mut st = SessionState::new();
    let mut last_loop = Instant::now();
    let mut last_request = Instant::now() - Duration::from_secs(10);
    let mut prev_master_plays = false;
    let mut prev_session_playing = false;
    let mut pending_start: Option<(i64, usize)> = None;
    let mut last_set_playing: Option<bool> = None;
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(5));
        let c = cfg.lock().map(|g| g.clone()).unwrap_or_default();
        link.enable(c.enabled);
        link.enable_start_stop_sync(c.start_stop);
        if !c.enabled {
            if let Ok(mut s) = status.lock() {
                *s = LinkStatus::default();
            }
            continue;
        }
        let dt = last_loop.elapsed().as_secs_f64().max(0.001);
        last_loop = Instant::now();
        link.capture_app(&mut st);
        let peers = link.num_peers();
        let now_us = link.clock_micros();
        let snap: ClockSnapshot = shared.clock.read().map(|(_, s)| s).unwrap_or_default();
        let engine_now = shared.epoch.elapsed().as_nanos() as i64;
        // Link time at which the sound of the buffer start is heard.
        let at_us =
            now_us - (engine_now - snap.host_ns as i64) / 1000 + (c.latency_ms * 1000.0) as i64;
        let master_plays = snap.playing && snap.bpm > 0.0 && snap.deck > 0;
        let deck = usize::from(snap.deck.saturating_sub(1));
        let source_sync = master_plays && shared.deck_status[deck].sync.get();
        // A deck without SYNC is the user's own tempo: it leads. A deck with
        // SYNC follows a session that others are in.
        let role = choose_role(
            master_plays,
            c.link_as_master,
            peers > 0 && source_sync,
            !source_sync,
        );
        let session_tempo = st.tempo();
        let q = c.quantum.max(1.0);
        let mut out_of_reach = false;
        match (role, master_plays) {
            (Role::Leading, true) => {
                let mut changed = false;
                if (session_tempo - snap.bpm).abs() > 0.01 {
                    st.set_tempo(snap.bpm, now_us);
                    changed = true;
                }
                let link_beat = st.beat_at_time(at_us, q);
                let err = master_phase_error(link_beat, snap.beat, q);
                if err.abs() > 0.02 {
                    if peers == 0 {
                        st.force_beat_at_time(snap.beat, at_us.max(0) as u64, q);
                        changed = true;
                    } else if last_request.elapsed() > Duration::from_secs(1) {
                        st.request_beat_at_time(snap.beat, at_us, q);
                        last_request = Instant::now();
                        changed = true;
                    }
                }
                if c.start_stop
                    && st.is_playing() != master_plays
                    && last_set_playing != Some(master_plays)
                {
                    st.set_is_playing(master_plays, at_us.max(0) as u64);
                    last_set_playing = Some(master_plays);
                    changed = true;
                }
                if changed {
                    link.commit_app(&st);
                }
            }
            (Role::Following, true) => {
                let link_beat = st.beat_at_time(at_us, q);
                // How far the master must move to be in phase with the session.
                let err = master_phase_error(snap.beat, link_beat, q);
                let p = &shared.decks[deck];
                let range = f64::from(p.pitch_range.get());
                let tempo_now = 1.0 + f64::from(p.pitch.get()) * range;
                let grid_bpm = snap.bpm / tempo_now.max(0.01);
                let target = follow_bpm(snap.bpm, session_tempo, err, dt, 60.0, 0.06);
                out_of_reach = out_of_range(session_tempo, grid_bpm, range);
                if let Some(pos) = pitch_for(target, grid_bpm, range) {
                    p.pitch.set(pos);
                }
            }
            _ => {}
        }
        if master_plays && c.start_stop && !prev_master_plays {
            last_set_playing = None;
        }
        // Start/stop from the session: the first loaded deck starts on the
        // next bar of the session; a stop pauses the master.
        let session_playing = st.is_playing();
        if c.start_stop && role == Role::Following {
            if session_playing && !prev_session_playing && !master_plays {
                if let Some(d) = first_loaded(shared) {
                    let beat = st.beat_at_time(now_us, q);
                    let next_bar = ((beat / q).floor() + 1.0) * q;
                    pending_start = Some((st.time_at_beat(next_bar, q), d));
                }
            }
            if !session_playing && prev_session_playing && master_plays {
                ctl.send(Command::Pause(deck));
            }
        }
        if let Some((t, d)) = pending_start {
            if now_us >= t {
                ctl.send(Command::Play(d));
                pending_start = None;
            }
        }
        prev_master_plays = master_plays;
        prev_session_playing = session_playing;
        if let Ok(mut s) = status.lock() {
            *s = LinkStatus {
                enabled: true,
                peers,
                tempo: session_tempo,
                role: Some(role),
                playing: session_playing,
                out_of_range: out_of_reach,
            };
        }
    }
    link.enable(false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A pretend master deck: a 120 BPM track whose pitch fader the adapter
    /// moves; every 5 ms it writes the clock snapshot like the audio
    /// callback does.
    fn feed(shared: Arc<Shared>, stop: Arc<std::sync::atomic::AtomicBool>, sync: bool) {
        std::thread::spawn(move || {
            shared.decks[0].pitch_range.set(0.08);
            shared.deck_status[0].sync.set(sync);
            let (mut beat, mut last) = (0.37f64, shared.epoch.elapsed().as_nanos() as u64);
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
                let now = shared.epoch.elapsed().as_nanos() as u64;
                let tempo = 1.0 + f64::from(shared.decks[0].pitch.get()) * 0.08;
                let bpm = 120.0 * tempo;
                beat += (now - last) as f64 * 1e-9 * bpm / 60.0;
                last = now;
                shared.clock.write(&ClockSnapshot {
                    host_ns: now,
                    beat,
                    bpm,
                    playing: true,
                    frames: 256,
                    deck: 1,
                });
            }
        });
    }

    fn enabled_config() -> LinkConfig {
        LinkConfig {
            enabled: true,
            ..Default::default()
        }
    }

    /// The master leads: a deck without SYNC sets tempo and phase of the
    /// session; another app in the session sees them (tempo exact, beats in
    /// phase to well under a millisecond after settling). Multicast needed:
    /// `cargo test --release link_follows_the_deck -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn link_follows_the_deck_that_leads() {
        let shared = Arc::new(Shared::new());
        let engine = core_audio::Engine::start(&core_audio::AudioConfig::default(), true);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        feed(shared.clone(), stop.clone(), false);
        let other = Link::new(100.0);
        other.enable(true);
        let me = LinkSync::start(shared.clone(), engine.controller());
        me.set_config(enabled_config());
        std::thread::sleep(Duration::from_secs(5));
        let mut st = SessionState::new();
        other.capture_app(&mut st);
        let status = me.status();
        println!("status {status:?}, other sees {:.4} BPM", st.tempo());
        assert_eq!(status.role, Some(core_audio::clock::Role::Leading));
        assert!((st.tempo() - 120.0).abs() < 0.05, "tempo {}", st.tempo());
        // The master's beat now (no latency set) and the session's beat now.
        let (_, snap) = shared.clock.read().unwrap();
        let t_engine = snap.host_ns as i64;
        let now_us = me.link().clock_micros();
        let engine_now = shared.epoch.elapsed().as_nanos() as i64;
        let at_us = now_us - (engine_now - t_engine) / 1000;
        let err = core_audio::clock::phase_error(
            core_audio::clock::phase_in_quantum(st.beat_at_time(at_us, 4.0), 4.0),
            core_audio::clock::phase_in_quantum(snap.beat, 4.0),
            4.0,
        );
        let ms = err.abs() * 60.0 / 120.0 * 1000.0;
        println!("phase difference {ms:.3} ms");
        assert!(ms < 6.0, "{ms} ms (adapter runs every 5 ms)");
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        me.stop();
    }

    /// A deck with SYNC joins a session that others are in: it does not take
    /// it over, it follows tempo and phase (pitch fader moved by the
    /// adapter). `cargo test --release a_synced_deck_follows -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn a_synced_deck_follows_the_session_without_taking_it_over() {
        let shared = Arc::new(Shared::new());
        let engine = core_audio::Engine::start(&core_audio::AudioConfig::default(), true);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let other = Link::new(126.0);
        other.enable(true);
        std::thread::sleep(Duration::from_millis(300));
        feed(shared.clone(), stop.clone(), true);
        let me = LinkSync::start(shared.clone(), engine.controller());
        me.set_config(enabled_config());
        // Wait for the peers to meet, then for the deck to settle.
        std::thread::sleep(Duration::from_secs(12));
        let mut st = SessionState::new();
        other.capture_app(&mut st);
        let status = me.status();
        let pitch = shared.decks[0].pitch.get();
        println!(
            "status {status:?}, session {:.3} BPM, pitch {pitch:.3}",
            st.tempo()
        );
        assert_eq!(status.role, Some(core_audio::clock::Role::Following));
        assert!(
            (st.tempo() - 126.0).abs() < 0.01,
            "the session kept its tempo: {}",
            st.tempo()
        );
        // 126 BPM on a 120 BPM track at ±8 % = pitch 0.625.
        assert!((f64::from(pitch) - 0.625).abs() < 0.05, "pitch {pitch}");
        // In phase with the session, within a few ms.
        let (_, snap) = shared.clock.read().unwrap();
        let now_us = me.link().clock_micros();
        let at_us =
            now_us - (shared.epoch.elapsed().as_nanos() as i64 - snap.host_ns as i64) / 1000;
        let err =
            crate::link::control::master_phase_error(snap.beat, st.beat_at_time(at_us, 4.0), 4.0);
        let ms = err.abs() * 60.0 / 126.0 * 1000.0;
        println!("phase difference {ms:.3} ms");
        assert!(ms < 5.0, "{ms} ms");
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        me.stop();
    }

    /// Two Link participants in one process find each other over the
    /// network (multicast): they agree on the tempo and their beats are in
    /// phase to well under a millisecond. Needs a network with multicast, so
    /// it is not part of the normal run (CI containers often block it):
    /// `cargo test --release two_link_participants -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn two_link_participants_agree_on_tempo_and_phase() {
        let a = Link::new(120.0);
        let b = Link::new(95.0);
        a.enable(true);
        b.enable(true);
        // Wait until they see each other (up to 10 s).
        let t0 = Instant::now();
        while (a.num_peers() == 0 || b.num_peers() == 0) && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(
            a.num_peers() > 0 && b.num_peers() > 0,
            "no peers found (multicast blocked?)"
        );
        // A sets 133 BPM.
        let mut sa = SessionState::new();
        a.capture_app(&mut sa);
        sa.set_tempo(133.0, a.clock_micros());
        a.commit_app(&sa);
        std::thread::sleep(Duration::from_secs(3));
        let (mut sa, mut sb) = (SessionState::new(), SessionState::new());
        a.capture_app(&mut sa);
        b.capture_app(&mut sb);
        assert!((sa.tempo() - 133.0).abs() < 0.01, "A {}", sa.tempo());
        assert!(
            (sb.tempo() - 133.0).abs() < 0.01,
            "B adopted {}",
            sb.tempo()
        );
        // Same instant on the same clock: the beats differ by less than 1 ms.
        let t = a.clock_micros();
        let (ba, bb) = (sa.beat_at_time(t, 4.0), sb.beat_at_time(t, 4.0));
        let diff_ms = ((ba - bb).abs() * 60.0 / 133.0) * 1000.0;
        println!(
            "tempo {} / {}, beat difference {diff_ms:.4} ms",
            sa.tempo(),
            sb.tempo()
        );
        assert!(diff_ms < 1.0, "{diff_ms} ms");
    }
}
