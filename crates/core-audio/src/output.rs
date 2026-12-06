//! Audio output: device enumeration and stream management (cpal), plus a
//! "null" output that drives the engine from a timer thread when no device
//! is available (or when the app runs headless for screenshots).

use crate::timecode_abs::AbsDecoder;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use serde::{Deserialize, Serialize};

use crate::engine::EngineCore;
use crate::params::Shared;

/// User audio settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// Driver/host name (`"WASAPI"`, `"ASIO"`, `"CoreAudio"`, `"ALSA"`, `"JACK"`).
    pub host: Option<String>,
    /// Output device name.
    pub device: Option<String>,
    /// Requested sample rate.
    pub sample_rate: Option<u32>,
    /// Requested buffer size in frames.
    pub buffer_frames: Option<u32>,
    /// First channel of the master pair (0-based).
    pub master_channel: u32,
    /// First channel of the headphone pair, if any.
    pub cue_channel: Option<u32>,
    /// Split headphone mode on stereo devices.
    pub cue_split: bool,
    /// No sound card: the engine runs on a timer (silent output) – for
    /// playing only through the network speakers.
    pub no_device: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            host: None,
            device: None,
            sample_rate: None,
            buffer_frames: Some(256),
            master_channel: 0,
            cue_channel: None,
            cue_split: false,
            no_device: false,
        }
    }
}

/// Description of an output device.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceInfo {
    /// Device name.
    pub name: String,
    /// Maximum number of output channels.
    pub max_channels: u16,
    /// Supported standard sample rates.
    pub sample_rates: Vec<u32>,
    /// Supported buffer size range, if the driver reports one.
    pub buffer_range: Option<(u32, u32)>,
    /// Default sample rate.
    pub default_rate: u32,
    /// Is this the host's default device?
    pub is_default: bool,
}

const STANDARD_RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];

/// Names of the audio hosts (drivers) compiled into this build.
pub fn list_hosts() -> Vec<String> {
    cpal::available_hosts()
        .into_iter()
        .map(|h| h.name().to_string())
        .collect()
}

fn find_host(name: Option<&str>) -> cpal::Host {
    if let Some(n) = name {
        for id in cpal::available_hosts() {
            if id.name().eq_ignore_ascii_case(n) {
                if let Ok(h) = cpal::host_from_id(id) {
                    return h;
                }
            }
        }
    }
    cpal::default_host()
}

/// List the output devices of a host.
pub fn list_devices(host: Option<&str>) -> Vec<DeviceInfo> {
    let host = find_host(host);
    let default_name = host.default_output_device().and_then(|d| d.name().ok());
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| {
            let name = d.name().ok()?;
            let mut max_channels = 0;
            let mut rates = Vec::new();
            let mut buffer_range = None;
            if let Ok(cfgs) = d.supported_output_configs() {
                for c in cfgs {
                    max_channels = max_channels.max(c.channels());
                    for r in STANDARD_RATES {
                        if c.min_sample_rate().0 <= r
                            && r <= c.max_sample_rate().0
                            && !rates.contains(&r)
                        {
                            rates.push(r);
                        }
                    }
                    if let cpal::SupportedBufferSize::Range { min, max } = c.buffer_size() {
                        buffer_range = Some((*min, *max));
                    }
                }
            }
            rates.sort_unstable();
            let default_rate = d
                .default_output_config()
                .map(|c| c.sample_rate().0)
                .unwrap_or(48_000);
            Some(DeviceInfo {
                is_default: default_name.as_deref() == Some(name.as_str()),
                name,
                max_channels,
                sample_rates: rates,
                buffer_range,
                default_rate,
            })
        })
        .collect()
}

enum Backend {
    /// Kept alive only: dropping the stream stops the audio.
    #[allow(dead_code)]
    Cpal(cpal::Stream),
    Null {
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    },
}

/// A running output stream.
pub struct RunningOutput {
    backend: Backend,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Number of output channels.
    pub channels: u16,
    /// Requested buffer size (frames), `None` = driver default.
    pub buffer_frames: Option<u32>,
    /// Host name.
    pub host: String,
    /// Device name.
    pub device: String,
}

impl RunningOutput {
    /// Is this the silent fallback output?
    pub fn is_null(&self) -> bool {
        matches!(self.backend, Backend::Null { .. })
    }
    /// Nominal latency in milliseconds (one buffer).
    pub fn latency_ms(&self) -> f32 {
        let frames = self.buffer_frames.unwrap_or(512);
        frames as f32 * 1000.0 / self.sample_rate.max(1) as f32
    }
}

impl Drop for RunningOutput {
    fn drop(&mut self) {
        if let Backend::Null { stop, thread } = &mut self.backend {
            stop.store(true, Ordering::Relaxed);
            if let Some(t) = thread.take() {
                let _ = t.join();
            }
        }
    }
}

/// Decide the stream parameters for a device without starting it.
pub fn resolve_rate(cfg: &AudioConfig) -> u32 {
    let host = find_host(cfg.host.as_deref());
    let dev = pick_device(&host, cfg.device.as_deref());
    match dev {
        Some(d) => {
            let def = d
                .default_output_config()
                .map(|c| c.sample_rate().0)
                .unwrap_or(48_000);
            cfg.sample_rate.unwrap_or(def)
        }
        None => cfg.sample_rate.unwrap_or(48_000),
    }
}

fn pick_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    if let Some(n) = name {
        if let Ok(mut it) = host.output_devices() {
            if let Some(d) = it.find(|d| d.name().map(|x| x == n).unwrap_or(false)) {
                return Some(d);
            }
        }
    }
    host.default_output_device()
}

/// Start a real output stream. `make_core` receives the final sample rate.
pub fn start_cpal(
    cfg: &AudioConfig,
    shared: Arc<Shared>,
    make_core: &mut dyn FnMut(u32) -> EngineCore,
) -> Result<RunningOutput, String> {
    let host = find_host(cfg.host.as_deref());
    let host_name = host.id().name().to_string();
    let device = pick_device(&host, cfg.device.as_deref())
        .ok_or_else(|| "Kein Audio-Ausgabegerät gefunden".to_string())?;
    let device_name = device.name().unwrap_or_else(|_| "?".into());
    let default = device
        .default_output_config()
        .map_err(|e| format!("Gerät liefert keine Konfiguration: {e}"))?;
    let rate = cfg.sample_rate.unwrap_or(default.sample_rate().0);
    // Use as many channels as needed for master + headphones.
    let needed = (cfg.master_channel + 2)
        .max(cfg.cue_channel.map(|c| c + 2).unwrap_or(2))
        .max(2) as u16;
    let mut channels = default.channels().max(2);
    let mut format = default.sample_format();
    if let Ok(cfgs) = device.supported_output_configs() {
        let mut best: Option<cpal::SupportedStreamConfigRange> = None;
        for c in cfgs {
            if c.min_sample_rate().0 <= rate
                && rate <= c.max_sample_rate().0
                && c.channels() >= needed
            {
                let better = match &best {
                    None => true,
                    Some(b) => {
                        // prefer f32, then fewer channels
                        let fb = b.sample_format() == cpal::SampleFormat::F32;
                        let fc = c.sample_format() == cpal::SampleFormat::F32;
                        (fc && !fb) || (fc == fb && c.channels() < b.channels())
                    }
                };
                if better {
                    best = Some(c);
                }
            }
        }
        if let Some(b) = best {
            channels = b.channels();
            format = b.sample_format();
        }
    }
    let mut last_err = String::new();
    let attempts: Vec<cpal::BufferSize> = match cfg.buffer_frames {
        Some(n) => vec![cpal::BufferSize::Fixed(n), cpal::BufferSize::Default],
        None => vec![cpal::BufferSize::Default],
    };
    for buffer in attempts {
        let stream_cfg = cpal::StreamConfig {
            channels,
            sample_rate: cpal::SampleRate(rate),
            buffer_size: buffer,
        };
        let core = make_core(rate);
        let result = match format {
            cpal::SampleFormat::F32 => build::<f32>(&device, &stream_cfg, core, shared.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&device, &stream_cfg, core, shared.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&device, &stream_cfg, core, shared.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&device, &stream_cfg, core, shared.clone()),
            cpal::SampleFormat::F64 => build::<f64>(&device, &stream_cfg, core, shared.clone()),
            other => Err(format!("Sampleformat {other:?} wird nicht unterstützt")),
        };
        match result {
            Ok(stream) => {
                stream.play().map_err(|e| e.to_string())?;
                shared.master.channels.set(channels as u32);
                let buffer_frames = match buffer {
                    cpal::BufferSize::Fixed(n) => Some(n),
                    cpal::BufferSize::Default => None,
                };
                tracing::info!(
                    "Audio: {host_name} / {device_name}, {rate} Hz, {channels} Kanäle, Puffer {:?}",
                    buffer_frames
                );
                return Ok(RunningOutput {
                    backend: Backend::Cpal(stream),
                    sample_rate: rate,
                    channels,
                    buffer_frames,
                    host: host_name,
                    device: device_name,
                });
            }
            Err(e) => {
                tracing::warn!("Stream mit {buffer:?} fehlgeschlagen: {e}");
                last_err = e;
            }
        }
    }
    Err(last_err)
}

fn build<T>(
    device: &cpal::Device,
    cfg: &cpal::StreamConfig,
    mut core: EngineCore,
    shared: Arc<Shared>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = cfg.channels as usize;
    let sr = cfg.sample_rate.0 as f64;
    // Scratch buffer allocated here, never inside the callback.
    let mut scratch = vec![0.0f32; 8192 * channels];
    let mut last: Option<Instant> = None;
    let mut warmup = 0u32;
    let err_shared = shared.clone();
    let data_cb = move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
        let start = Instant::now();
        if warmup == 0 && promote_rt((data.len() / channels.max(1)) as u32, sr as u32) {
            shared.master.rt_priority.set(true);
        }
        let frames = data.len() / channels.max(1);
        let expected = frames as f64 / sr;
        // Glitch detection: a callback that arrives much later than one
        // buffer period means the driver ran dry (audible dropout).
        if let Some(prev) = last {
            let gap = start.duration_since(prev).as_secs_f64();
            if warmup > 50 && gap > expected * 2.5 + 0.004 {
                shared.master.xruns.add(1);
            }
        }
        warmup = warmup.saturating_add(1);
        last = Some(start);
        let mut done = 0;
        while done < data.len() {
            let n = (data.len() - done).min(scratch.len());
            let buf = &mut scratch[..n];
            core.process(buf, channels);
            for (o, s) in data[done..done + n].iter_mut().zip(buf.iter()) {
                *o = T::from_sample(*s);
            }
            done += n;
        }
        let load = (start.elapsed().as_secs_f64() / expected.max(1e-6)) as f32;
        shared.master.load.set(load);
        shared.master.load_peak.fetch_max(load);
        if load > 1.0 {
            shared.master.overloads.add(1);
        }
        shared.master.block_frames.set(frames as u32);
        shared.master.callbacks.add(1);
    };
    let err_cb = move |e: cpal::StreamError| {
        // Called on a driver thread, not the real-time callback.
        match e {
            cpal::StreamError::DeviceNotAvailable => err_shared.master.device_lost.set(true),
            _ => {
                err_shared.master.xruns.add(1);
            }
        }
        tracing::error!("Audio-Stream-Fehler: {e}");
    };
    device
        .build_output_stream(cfg, data_cb, err_cb, None)
        .map_err(|e| e.to_string())
}

/// Start the silent fallback output that runs the engine on a timer.
pub fn start_null(
    sample_rate: u32,
    buffer_frames: u32,
    shared: Arc<Shared>,
    mut core: EngineCore,
) -> RunningOutput {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let frames = buffer_frames.max(64) as usize;
    shared.master.channels.set(2);
    let thread = std::thread::Builder::new()
        .name("cratedeck-null-audio".into())
        .spawn(move || {
            promote_rt(frames as u32, sample_rate);
            let mut buf = vec![0.0f32; frames * 2];
            let period = Duration::from_secs_f64(frames as f64 / sample_rate as f64);
            let mut next = Instant::now();
            while !s2.load(Ordering::Relaxed) {
                core.process(&mut buf, 2);
                shared.master.callbacks.add(1);
                shared.master.block_frames.set(frames as u32);
                next += period;
                let now = Instant::now();
                if next > now {
                    std::thread::sleep(next - now);
                } else {
                    next = now;
                }
            }
        })
        .ok();
    RunningOutput {
        backend: Backend::Null { stop, thread },
        sample_rate,
        channels: 2,
        buffer_frames: Some(frames as u32),
        host: "—".into(),
        device: "Kein Gerät (stumm)".into(),
    }
}

// ---------------------------------------------------------------------------
// Timecode input
// ---------------------------------------------------------------------------

/// List the input devices of a host (for timecode vinyl).
pub fn list_input_devices(host: Option<&str>) -> Vec<DeviceInfo> {
    let host = find_host(host);
    let default_name = host.default_input_device().and_then(|d| d.name().ok());
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| {
            let name = d.name().ok()?;
            let mut max_channels = 0;
            if let Ok(cfgs) = d.supported_input_configs() {
                for c in cfgs {
                    max_channels = max_channels.max(c.channels());
                }
            }
            let default_rate = d
                .default_input_config()
                .map(|c| c.sample_rate().0)
                .unwrap_or(48_000);
            Some(DeviceInfo {
                is_default: default_name.as_deref() == Some(name.as_str()),
                name,
                max_channels,
                sample_rates: Vec::new(),
                buffer_range: None,
                default_rate,
            })
        })
        .collect()
}

/// A running timecode input stream (dropping it stops the input).
pub struct TimecodeInput {
    shared: Arc<Shared>,
    #[allow(dead_code)]
    stream: cpal::Stream,
    /// Device name.
    pub device: String,
    /// Sample rate of the input.
    pub sample_rate: u32,
    /// Channels of the input stream.
    pub channels: u16,
}

/// Open the timecode input and decode it into the decks' vinyl parameters.
pub fn start_timecode(
    cfg: &crate::timecode::TimecodeConfig,
    shared: Arc<Shared>,
    preferred_rate: u32,
) -> Result<TimecodeInput, String> {
    use crate::timecode::TimecodeDecoder;
    let host = find_host(cfg.host.as_deref());
    let device = match &cfg.device {
        Some(n) => host
            .input_devices()
            .ok()
            .and_then(|mut it| it.find(|d| d.name().map(|x| &x == n).unwrap_or(false))),
        None => host.default_input_device(),
    }
    .ok_or_else(|| "Kein Audio-Eingang gefunden".to_string())?;
    let device_name = device.name().unwrap_or_else(|_| "?".into());
    let needed = cfg
        .channels
        .iter()
        .flatten()
        .map(|c| c + 2)
        .chain(cfg.mic_channel.map(|c| c + 1))
        .max()
        .unwrap_or(2)
        .max(2) as u16;
    let default = device
        .default_input_config()
        .map_err(|e| format!("Eingang liefert keine Konfiguration: {e}"))?;
    let mut rate = default.sample_rate().0;
    let mut channels = default.channels();
    let mut format = default.sample_format();
    if let Ok(cfgs) = device.supported_input_configs() {
        let mut best: Option<cpal::SupportedStreamConfigRange> = None;
        for c in cfgs {
            if c.channels() >= needed {
                let ok_rate = c.min_sample_rate().0 <= preferred_rate
                    && preferred_rate <= c.max_sample_rate().0;
                let better = match &best {
                    None => true,
                    Some(b) => {
                        let b_ok = b.min_sample_rate().0 <= preferred_rate
                            && preferred_rate <= b.max_sample_rate().0;
                        (ok_rate && !b_ok) || (ok_rate == b_ok && c.channels() < b.channels())
                    }
                };
                if better {
                    best = Some(c);
                }
            }
        }
        if let Some(b) = best {
            channels = b.channels();
            format = b.sample_format();
            if b.min_sample_rate().0 <= preferred_rate && preferred_rate <= b.max_sample_rate().0 {
                rate = preferred_rate;
            } else {
                rate = b.max_sample_rate().0.min(rate.max(b.min_sample_rate().0));
            }
        }
    }
    if channels < needed {
        return Err(format!(
            "Der Eingang hat nur {channels} Kanäle, benötigt werden {needed}"
        ));
    }
    let stream_cfg = cpal::StreamConfig {
        channels,
        sample_rate: cpal::SampleRate(rate),
        buffer_size: cpal::BufferSize::Default,
    };
    // Decoders are created here; the callback only uses them.
    let decoders: Vec<(usize, usize, TimecodeDecoder, AbsDecoder)> = cfg
        .channels
        .iter()
        .enumerate()
        .filter_map(|(d, c)| {
            c.map(|c| {
                (
                    d,
                    c as usize,
                    TimecodeDecoder::new(rate, cfg.kind, cfg.invert[d], cfg.rpm45),
                    AbsDecoder::new(rate, cfg.kind, cfg.invert[d]),
                )
            })
        })
        .collect();
    let stream = match format {
        cpal::SampleFormat::F32 => build_input::<f32>(
            &device,
            &stream_cfg,
            decoders,
            cfg.mic_channel,
            shared.clone(),
        ),
        cpal::SampleFormat::I16 => build_input::<i16>(
            &device,
            &stream_cfg,
            decoders,
            cfg.mic_channel,
            shared.clone(),
        ),
        cpal::SampleFormat::U16 => build_input::<u16>(
            &device,
            &stream_cfg,
            decoders,
            cfg.mic_channel,
            shared.clone(),
        ),
        cpal::SampleFormat::I32 => build_input::<i32>(
            &device,
            &stream_cfg,
            decoders,
            cfg.mic_channel,
            shared.clone(),
        ),
        other => Err(format!("Sampleformat {other:?} wird nicht unterstützt")),
    }?;
    shared.live.rate.set(rate);
    stream.play().map_err(|e| e.to_string())?;
    tracing::info!("Timecode-Eingang: {device_name}, {rate} Hz, {channels} Kanäle");
    Ok(TimecodeInput {
        shared,
        stream,
        device: device_name,
        sample_rate: rate,
        channels,
    })
}

fn build_input<T>(
    device: &cpal::Device,
    cfg: &cpal::StreamConfig,
    mut decoders: Vec<(usize, usize, crate::timecode::TimecodeDecoder, AbsDecoder)>,
    mic: Option<u32>,
    shared: Arc<Shared>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ch = cfg.channels as usize;
    let mut promoted = false;
    let mut scope_n = 0u32;
    let rate = cfg.sample_rate.0;
    let data_cb = move |data: &[T], _: &cpal::InputCallbackInfo| {
        if !promoted {
            promoted = true;
            let frames = (data.len() / ch.max(1)) as u32;
            let _ = promote_rt(frames, rate);
        }
        // Real-time: no allocation, no locks – decode and publish atomics.
        for frame in data.chunks_exact(ch.max(1)) {
            scope_n = scope_n.wrapping_add(1);
            if let Some(m) = mic {
                let x = <f32 as FromSample<T>>::from_sample_(frame[m as usize]);
                shared.live_bus[crate::NUM_DECKS].push(x, x);
            }
            for (d, c, dec, abs) in decoders.iter_mut() {
                let l = <f32 as FromSample<T>>::from_sample_(frame[*c]);
                let r = <f32 as FromSample<T>>::from_sample_(frame[*c + 1]);
                dec.push(l, r);
                abs.push(l, r);
                if shared.decks[*d].live.get() {
                    shared.live_bus[*d].push(l, r);
                }
                if scope_n.is_multiple_of(24) {
                    let p = &shared.decks[*d];
                    let i = p.tc_scope_idx.get() as usize % 64;
                    p.tc_scope[i * 2].set(l);
                    p.tc_scope[i * 2 + 1].set(r);
                    p.tc_scope_idx.set((i as u32 + 1) % 64);
                }
            }
        }
        for (d, _, dec, abs) in decoders.iter() {
            let p = &shared.decks[*d];
            p.vinyl_speed.set(dec.speed());
            p.vinyl_signal.set(dec.quality());
            let rd = abs.reading();
            p.tc_pos.set(rd.seconds.unwrap_or(-1.0));
            p.tc_abs_quality.set(rd.quality);
            let f = abs.format();
            p.tc_remaining.set(match rd.cycles {
                Some(c) => (f.safe as f64 - c as f64) as f32 / f.resolution as f32,
                None => -1.0,
            });
        }
    };
    let err_cb = |e: cpal::StreamError| tracing::error!("Timecode-Eingang: {e}");
    device
        .build_input_stream(cfg, data_cb, err_cb, None)
        .map_err(|e| e.to_string())
}

/// Raise the calling (audio) thread to real-time priority.
///
/// Called once from inside the first audio callback (MMCSS "Pro Audio" on
/// Windows, Mach time-constraint on macOS, RTKit/SCHED_FIFO on Linux). The
/// priority stays for the thread's lifetime, so the handle is intentionally
/// leaked. Returns `true` on success; failure is harmless (normal priority).
fn promote_rt(buffer_frames: u32, sample_rate: u32) -> bool {
    match audio_thread_priority::promote_current_thread_to_real_time(buffer_frames, sample_rate) {
        Ok(handle) => {
            // Never drop: on some platforms dropping would demote the thread.
            let _ = std::mem::ManuallyDrop::new(handle);
            true
        }
        Err(_) => false,
    }
}

/// A running audio-input stream that records a sample (dropping it stops).
pub struct CaptureInput {
    #[allow(dead_code)]
    stream: cpal::Stream,
    /// Recorded frames (interleaved stereo) for the GUI side.
    pub rx: rtrb::Consumer<f32>,
    /// Input sample rate.
    pub sample_rate: u32,
}

/// Open the audio input (device from the timecode settings, first two
/// channels) and record into a ring buffer: after `delay_secs`, for
/// `length_secs` (or until stopped). Status goes to
/// [`crate::params::SamplerStatus`].
pub fn start_capture_input(
    cfg: &crate::timecode::TimecodeConfig,
    shared: Arc<Shared>,
    length_secs: Option<f64>,
    delay_secs: f64,
) -> Result<CaptureInput, String> {
    let host = find_host(cfg.host.as_deref());
    let device = match &cfg.device {
        Some(n) => host
            .input_devices()
            .ok()
            .and_then(|mut it| it.find(|d| d.name().map(|x| &x == n).unwrap_or(false))),
        None => host.default_input_device(),
    }
    .ok_or_else(|| "Kein Audio-Eingang gefunden".to_string())?;
    let default = device
        .default_input_config()
        .map_err(|e| format!("Eingang liefert keine Konfiguration: {e}"))?;
    let rate = default.sample_rate().0;
    let channels = default.channels().max(1);
    let stream_cfg = cpal::StreamConfig {
        channels,
        sample_rate: cpal::SampleRate(rate),
        buffer_size: cpal::BufferSize::Default,
    };
    // Allocated here, never in the callback.
    let (tx, rx) =
        rtrb::RingBuffer::<f32>::new(rate as usize * 2 * crate::capture::CAPTURE_SECONDS);
    let delay = (delay_secs.max(0.0) * rate as f64).round() as u64;
    let target = length_secs.map(|s| (s * rate as f64).round() as u64);
    let st = &shared.sampler_status;
    st.rec_target.set(target.unwrap_or(0));
    st.rec_frames.set(0);
    st.rec_overflow.set(false);
    st.rec_state.set(if delay > 0 {
        crate::capture::state::WAITING
    } else {
        crate::capture::state::RECORDING
    });
    let stream = match default.sample_format() {
        cpal::SampleFormat::F32 => {
            build_capture::<f32>(&device, &stream_cfg, tx, shared.clone(), delay, target)
        }
        cpal::SampleFormat::I16 => {
            build_capture::<i16>(&device, &stream_cfg, tx, shared.clone(), delay, target)
        }
        cpal::SampleFormat::U16 => {
            build_capture::<u16>(&device, &stream_cfg, tx, shared.clone(), delay, target)
        }
        cpal::SampleFormat::I32 => {
            build_capture::<i32>(&device, &stream_cfg, tx, shared.clone(), delay, target)
        }
        other => Err(format!("Sampleformat {other:?} wird nicht unterstützt")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(CaptureInput {
        stream,
        rx,
        sample_rate: rate,
    })
}

fn build_capture<T>(
    device: &cpal::Device,
    cfg: &cpal::StreamConfig,
    mut tx: rtrb::Producer<f32>,
    shared: Arc<Shared>,
    mut delay: u64,
    mut left: Option<u64>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    use crate::capture::state;
    let ch = cfg.channels as usize;
    let mut recorded = 0u64;
    let mut done = false;
    let data_cb = move |data: &[T], _: &cpal::InputCallbackInfo| {
        // Real-time: no allocation, no locks – copy into the ring buffer.
        if done {
            return;
        }
        let st = &shared.sampler_status;
        for frame in data.chunks_exact(ch.max(1)) {
            if delay > 0 {
                delay -= 1;
                continue;
            }
            if left == Some(0) || tx.slots() < 2 {
                done = true;
                break;
            }
            let l = <f32 as FromSample<T>>::from_sample_(frame[0]);
            let r = if ch > 1 {
                <f32 as FromSample<T>>::from_sample_(frame[1])
            } else {
                l
            };
            let _ = tx.push(l);
            let _ = tx.push(r);
            recorded += 1;
            if let Some(x) = left.as_mut() {
                *x -= 1;
            }
        }
        st.rec_frames.set(recorded);
        if done || left == Some(0) {
            done = true;
            st.rec_state.set(state::IDLE);
            st.rec_seq.set(st.rec_seq.get().wrapping_add(1));
        } else if delay == 0 {
            st.rec_state.set(state::RECORDING);
        }
    };
    let err_cb = |e: cpal::StreamError| tracing::error!("Sample-Eingang: {e}");
    device
        .build_input_stream(cfg, data_cb, err_cb, None)
        .map_err(|e| e.to_string())
}

impl Drop for TimecodeInput {
    fn drop(&mut self) {
        // No live input any more: the live decks fall silent, the UI greys out.
        self.shared.live.rate.set(0);
    }
}

#[cfg(test)]
mod rt_tests {
    #[test]
    fn thread_can_be_promoted_to_real_time() {
        let ok = std::thread::spawn(|| super::promote_rt(256, 48_000))
            .join()
            .unwrap();
        // On CI containers without RT rights this may fail; it must not panic.
        eprintln!("real-time priority: {ok}");
        #[cfg(target_os = "windows")]
        assert!(ok, "MMCSS promotion should work on Windows");
    }
}
