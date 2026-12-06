//! The output: one streamer thread turns the incoming PCM into packets at
//! real-time pace (resampled to 44.1 kHz, rate nudged by the queue fill),
//! and hands every packet to one worker per speaker. A worker owns the
//! session of its speaker: connect, send, service, reconnect. A slow or
//! lost speaker never holds up the others – packets are only offered with
//! `try_send`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender as Tx, TrySendError};
use rsa::RsaPublicKey;
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

use crate::alac;
use crate::crypto::StreamKey;
use crate::rate::rate_ratio;
use crate::rtp::{Clock, Packet, RATE};
use crate::session::{RaopConfig, RaopSender};
use crate::txt::DeviceInfo;
use crate::{Error, Sender};

/// Frames per packet.
const FRAMES: usize = alac::FRAMES;
/// Audio waits this long before the first packet (also the fill the rate
/// control aims at).
const PREFILL: usize = (RATE as usize) / 10;
/// Input frames per resampler call.
const CHUNK: usize = 1024;

/// A block of interleaved stereo samples at `rate`.
#[derive(Debug, Clone)]
pub struct PcmBlock {
    /// Sample rate.
    pub rate: u32,
    /// Interleaved stereo.
    pub samples: Vec<f32>,
}

/// Where the audio comes from (the app adapts the master tap).
pub trait PcmSource: Send {
    /// The next block, waiting up to `wait`.
    fn recv(&mut self, wait: Duration) -> Option<PcmBlock>;
    /// Frames waiting in the source.
    fn queued_frames(&self) -> usize;
}

/// Settings of the output.
#[derive(Clone)]
pub struct OutputConfig {
    /// Target latency in seconds (0.5 … 5).
    pub latency_secs: f64,
    /// The speakers' RSA key (the well-known RAOP key if `None`).
    pub receiver_key: Option<RsaPublicKey>,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            latency_secs: 2.0,
            receiver_key: None,
        }
    }
}

/// A speaker to play to.
#[derive(Clone)]
pub struct DeviceSpec {
    /// The speaker.
    pub info: DeviceInfo,
    /// Password.
    pub password: Option<String>,
    /// Volume 0..1.
    pub volume: f32,
}

/// What a speaker session is doing.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum DeviceState {
    /// Connecting.
    #[default]
    Connecting,
    /// Playing.
    Playing,
    /// Lost; next attempt in `secs`.
    Retrying {
        /// Seconds until the next attempt.
        secs: u64,
        /// Why.
        reason: Error,
    },
    /// Gave up (wrong password).
    Failed(Error),
}

/// Status of one speaker.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeviceStatus {
    /// Speaker id.
    pub id: String,
    /// Name.
    pub name: String,
    /// State.
    pub state: DeviceState,
    /// Volume.
    pub volume: f32,
    /// Delay of this speaker in seconds.
    pub latency: f64,
}

enum Cmd {
    Volume(f32),
    Metadata {
        title: String,
        artist: String,
        album: String,
        due: Instant,
        rtp: u32,
    },
}

struct Worker {
    id: String,
    spec: DeviceSpec,
    packets: Tx<Arc<Packet>>,
    cmds: Tx<Cmd>,
    status: Arc<Mutex<DeviceStatus>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

struct Shared {
    workers: Mutex<Vec<Worker>>,
    clock: OnceLock<Clock>,
    stop: AtomicBool,
    key: StreamKey,
    cfg: OutputConfig,
    underruns: std::sync::atomic::AtomicU64,
}

/// The running output.
pub struct Output {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

fn backoff(n: u32) -> u64 {
    [1, 2, 5, 10, 30][(n as usize).min(4)]
}

fn run_worker(
    spec: DeviceSpec,
    shared: Arc<Shared>,
    packets: Receiver<Arc<Packet>>,
    cmds: Receiver<Cmd>,
    status: Arc<Mutex<DeviceStatus>>,
    stop: Arc<AtomicBool>,
) {
    let set = |s: DeviceState, latency: f64| {
        if let Ok(mut st) = status.lock() {
            st.state = s;
            st.latency = latency;
        }
    };
    let mut volume = spec.volume;
    let mut attempt = 0u32;
    let stopped = || stop.load(Ordering::Relaxed) || shared.stop.load(Ordering::Relaxed);
    while !stopped() {
        set(DeviceState::Connecting, 0.0);
        // Start with the oldest packet we hold; the speaker skips what is
        // already late.
        let first = loop {
            if stopped() {
                return;
            }
            if let Ok(p) = packets.recv_timeout(Duration::from_millis(100)) {
                break p;
            }
        };
        let Some(clock) = shared.clock.get().copied() else {
            continue;
        };
        let mut s = RaopSender::new(RaopConfig {
            device: spec.info.clone(),
            password: spec.password.clone(),
            receiver_key: shared.cfg.receiver_key.clone(),
            stream_key: shared.key.clone(),
            latency_secs: shared.cfg.latency_secs,
            clock,
        });
        s.set_volume(volume).ok();
        let result = s.connect(&first).and_then(|_| {
            set(DeviceState::Playing, s.latency());
            attempt = 0;
            let mut pending: VecDeque<Cmd> = VecDeque::new();
            s.send(&first)?;
            while !stopped() {
                match packets.recv_timeout(Duration::from_millis(2)) {
                    Ok(p) => s.send(&p)?,
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(_) => return Ok(()),
                }
                while let Ok(c) = cmds.try_recv() {
                    match c {
                        Cmd::Volume(v) => {
                            volume = v;
                            s.set_volume(v)?;
                            if let Ok(mut st) = status.lock() {
                                st.volume = v;
                            }
                        }
                        m => pending.push_back(m),
                    }
                }
                // Track information goes out when the new track is heard.
                while pending.front().is_some_and(
                    |c| matches!(c, Cmd::Metadata { due, .. } if *due <= Instant::now()),
                ) {
                    if let Some(Cmd::Metadata {
                        title,
                        artist,
                        album,
                        rtp,
                        ..
                    }) = pending.pop_front()
                    {
                        s.set_metadata(&title, &artist, &album, rtp)?;
                    }
                }
                s.service()?;
            }
            Ok(())
        });
        s.close();
        let err = match result {
            Ok(()) => return,
            Err(e) => e,
        };
        if stopped() {
            return;
        }
        if err == Error::Password {
            set(DeviceState::Failed(err), 0.0);
            return;
        }
        let secs = backoff(attempt);
        attempt += 1;
        tracing::warn!(
            "AirPlay {}: {err} – neuer Versuch in {secs} s",
            spec.info.name
        );
        let until = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < until && !stopped() {
            set(
                DeviceState::Retrying {
                    secs: until.saturating_duration_since(Instant::now()).as_secs() + 1,
                    reason: err.clone(),
                },
                0.0,
            );
            // Keep the queue short while waiting.
            while packets.try_recv().is_ok() {}
            while cmds.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

struct Resample {
    rate: u32,
    rs: SincFixedIn<f32>,
}

impl Resample {
    fn new(rate: u32) -> Option<Self> {
        let p = SincInterpolationParameters {
            sinc_len: 128,
            f_cutoff: 0.95,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let rs = SincFixedIn::<f32>::new(RATE as f64 / rate as f64, 1.05, p, CHUNK, 2).ok()?;
        Some(Self { rate, rs })
    }
}

fn run_streamer(mut source: Box<dyn PcmSource>, shared: Arc<Shared>) {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let (mut seq, mut ts): (u16, u32) = (rng.gen(), rng.gen());
    let mut resampler: Option<Resample> = None;
    let mut inq: [Vec<f32>; 2] = [Vec::new(), Vec::new()];
    let mut outq: VecDeque<i16> = VecDeque::new();
    let mut frames_sent = 0u64;
    let mut started = false;
    let mut first = true;
    let mut clock: Option<Clock> = None;
    while !shared.stop.load(Ordering::Relaxed) {
        if let Some(b) = source.recv(Duration::from_millis(2)) {
            if resampler.as_ref().map(|r| r.rate) != Some(b.rate) {
                resampler = Resample::new(b.rate);
                inq[0].clear();
                inq[1].clear();
            }
            for f in b.samples.as_chunks::<2>().0 {
                inq[0].push(f[0]);
                inq[1].push(f[1]);
            }
        }
        // Resample whole chunks, the ratio following the fill level.
        if let Some(r) = resampler.as_mut() {
            while inq[0].len() >= CHUNK {
                let fill = (outq.len() / 2) as f64
                    + (source.queued_frames() + inq[0].len()) as f64 * RATE as f64 / r.rate as f64;
                let _ =
                    r.rs.set_resample_ratio_relative(rate_ratio(fill, PREFILL as f64), true);
                let chunk = [&inq[0][..CHUNK], &inq[1][..CHUNK]];
                if let Ok(out) = r.rs.process(&chunk, None) {
                    for (l, rr) in out[0].iter().zip(out[1].iter()) {
                        outq.push_back((l.clamp(-1.0, 1.0) * 32_767.0).round() as i16);
                        outq.push_back((rr.clamp(-1.0, 1.0) * 32_767.0).round() as i16);
                    }
                }
                inq[0].drain(..CHUNK);
                inq[1].drain(..CHUNK);
            }
        }
        if !started && outq.len() / 2 >= PREFILL {
            let c = Clock::now(ts);
            let _ = shared.clock.set(c);
            clock = Some(c);
            started = true;
        }
        let Some(c) = clock else { continue };
        // Packets that are due (real-time pace).
        while Instant::now() >= c.due(frames_sent) {
            let mut pcm = Vec::with_capacity(FRAMES * 2);
            if outq.len() >= FRAMES * 2 {
                pcm.extend(outq.drain(..FRAMES * 2));
            } else {
                // Underrun: the engine stopped delivering. Silence keeps
                // the time line right.
                pcm.extend(outq.drain(..));
                pcm.resize(FRAMES * 2, 0);
                shared.underruns.fetch_add(1, Ordering::Relaxed);
            }
            let p = Arc::new(Packet {
                seq,
                ts,
                first,
                alac: alac::encode(&pcm),
                pcm: alac::pcm_be(&pcm),
            });
            first = false;
            seq = seq.wrapping_add(1);
            ts = ts.wrapping_add(FRAMES as u32);
            frames_sent += FRAMES as u64;
            if let Ok(ws) = shared.workers.lock() {
                for w in ws.iter() {
                    match w.packets.try_send(p.clone()) {
                        Ok(()) | Err(TrySendError::Full(_)) => {}
                        Err(TrySendError::Disconnected(_)) => {}
                    }
                }
            }
        }
    }
}

impl Output {
    /// Start streaming what `source` delivers.
    pub fn start(source: Box<dyn PcmSource>, mut cfg: OutputConfig) -> Self {
        cfg.latency_secs = cfg.latency_secs.clamp(0.5, 5.0);
        let shared = Arc::new(Shared {
            workers: Mutex::new(Vec::new()),
            clock: OnceLock::new(),
            stop: AtomicBool::new(false),
            key: StreamKey::random(),
            cfg,
            underruns: Default::default(),
        });
        let s2 = shared.clone();
        let thread = std::thread::Builder::new()
            .name("cratedeck-airplay-stream".into())
            .spawn(move || run_streamer(source, s2))
            .ok();
        Self { shared, thread }
    }

    /// Play to exactly these speakers: new ones are connected, missing ones
    /// disconnected, volume changes applied.
    pub fn set_devices(&self, specs: Vec<DeviceSpec>) {
        let Ok(mut ws) = self.shared.workers.lock() else {
            return;
        };
        let mut gone = Vec::new();
        ws.retain_mut(|w| match specs.iter().find(|s| s.info.id == w.id) {
            Some(s) => {
                if (s.volume - w.spec.volume).abs() > f32::EPSILON {
                    w.spec.volume = s.volume;
                    let _ = w.cmds.try_send(Cmd::Volume(s.volume));
                }
                true
            }
            None => {
                w.stop.store(true, Ordering::Relaxed);
                gone.push(w.thread.take());
                false
            }
        });
        for s in specs {
            if ws.iter().any(|w| w.id == s.info.id) {
                continue;
            }
            let (ptx, prx) = crossbeam_channel::bounded(256);
            let (ctx, crx) = crossbeam_channel::bounded(32);
            let status = Arc::new(Mutex::new(DeviceStatus {
                id: s.info.id.clone(),
                name: s.info.name.clone(),
                state: DeviceState::Connecting,
                volume: s.volume,
                latency: 0.0,
            }));
            let stop = Arc::new(AtomicBool::new(false));
            let (sp, sh, st, sto) = (s.clone(), self.shared.clone(), status.clone(), stop.clone());
            let thread = std::thread::Builder::new()
                .name(format!("cratedeck-airplay-{}", s.info.id))
                .spawn(move || run_worker(sp, sh, prx, crx, st, sto))
                .ok();
            ws.push(Worker {
                id: s.info.id.clone(),
                spec: s,
                packets: ptx,
                cmds: ctx,
                status,
                stop,
                thread,
            });
        }
        drop(ws);
        // Closing sessions can take a moment: not under the lock.
        for t in gone.into_iter().flatten() {
            let _ = std::thread::Builder::new().spawn(move || {
                let _ = t.join();
            });
        }
    }

    /// Status of every speaker.
    pub fn status(&self) -> Vec<DeviceStatus> {
        self.shared
            .workers
            .lock()
            .map(|ws| {
                ws.iter()
                    .filter_map(|w| w.status.lock().ok().map(|s| s.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Delay between the master and the sound from the speakers (seconds):
    /// the largest speaker latency plus what waits in our queues.
    pub fn delay_secs(&self) -> f64 {
        let lat = self
            .status()
            .iter()
            .filter(|s| s.state == DeviceState::Playing)
            .map(|s| s.latency)
            .fold(0.0, f64::max);
        if lat > 0.0 {
            lat + PREFILL as f64 / RATE as f64
        } else {
            0.0
        }
    }

    /// Show the track on all speakers when it is heard (after the delay).
    pub fn send_metadata(&self, title: &str, artist: &str, album: &str) {
        let Some(clock) = self.shared.clock.get() else {
            return;
        };
        let rtp = clock.rtp_at(Instant::now());
        let Ok(ws) = self.shared.workers.lock() else {
            return;
        };
        for w in ws.iter() {
            let lat = w.status.lock().map(|s| s.latency).unwrap_or(0.0);
            let _ = w.cmds.try_send(Cmd::Metadata {
                title: title.into(),
                artist: artist.into(),
                album: album.into(),
                due: Instant::now() + Duration::from_secs_f64(lat),
                rtp,
            });
        }
    }

    /// Times the sender had no audio (the engine stopped delivering).
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let threads: Vec<_> = self
            .shared
            .workers
            .lock()
            .map(|mut ws| {
                ws.iter()
                    .for_each(|w| w.stop.store(true, Ordering::Relaxed));
                ws.drain(..).filter_map(|mut w| w.thread.take()).collect()
            })
            .unwrap_or_default();
        for t in threads {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_pauses_grow() {
        let s: Vec<u64> = (0..7).map(backoff).collect();
        assert_eq!(s, [1, 2, 5, 10, 30, 30, 30]);
    }
}
