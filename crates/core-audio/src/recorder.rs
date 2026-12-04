//! Master recording to WAV or FLAC.
//!
//! The audio callback pushes master samples into a lock-free ring buffer
//! (only while `MasterStatus::recording` is set). A dedicated writer thread
//! drains it every few milliseconds and streams the data to disk, so file
//! I/O never happens on the audio thread.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use flacenc::component::{BitRepr, Stream, StreamInfo};
use flacenc::error::Verify;
use flacenc::source::{Context, Fill, FrameBuf};
use rtrb::Consumer;

use crate::params::Shared;

/// Output file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RecordFormat {
    /// 24-bit PCM WAV.
    Wav,
    /// 24-bit FLAC.
    Flac,
}

impl RecordFormat {
    /// File extension.
    pub fn extension(self) -> &'static str {
        match self {
            RecordFormat::Wav => "wav",
            RecordFormat::Flac => "flac",
        }
    }
}

enum Msg {
    Start {
        path: PathBuf,
        format: RecordFormat,
        sample_rate: u32,
    },
    Stop,
    NewSource(Consumer<f32>),
    Quit,
}

/// State visible to the GUI.
#[derive(Debug, Clone, Default)]
pub struct RecorderInfo {
    /// File currently being written.
    pub current: Option<PathBuf>,
    /// Last finished file.
    pub last_file: Option<PathBuf>,
    /// Last error.
    pub error: Option<String>,
}

/// Handle to the recorder thread.
pub struct Recorder {
    tx: Sender<Msg>,
    info: Arc<Mutex<RecorderInfo>>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

const BITS: usize = 24;
const SCALE: f32 = 8_388_607.0;
const FLAC_BLOCK: usize = 4096;

enum Sink {
    Wav(hound::WavWriter<BufWriter<File>>),
    Flac(Box<FlacWriter>),
}

struct FlacWriter {
    file: BufWriter<File>,
    info: StreamInfo,
    config: flacenc::error::Verified<flacenc::config::Encoder>,
    fill: (FrameBuf, Context),
    pending: Vec<i32>,
    frame_no: usize,
}

fn flac_header_bytes(stream: &Stream) -> Result<Vec<u8>, String> {
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream
        .write(&mut sink)
        .map_err(|_| "FLAC-Header konnte nicht geschrieben werden".to_string())?;
    Ok(sink.as_slice().to_vec())
}

impl FlacWriter {
    fn create(path: &PathBuf, sr: u32) -> Result<Self, String> {
        let info = StreamInfo::new(sr as usize, 2, BITS).map_err(|e| format!("{e:?}"))?;
        let mut file = BufWriter::new(File::create(path).map_err(|e| e.to_string())?);
        file.write_all(&flac_header_bytes(&Stream::with_stream_info(info.clone()))?)
            .map_err(|e| e.to_string())?;
        let config = flacenc::config::Encoder::default()
            .into_verified()
            .map_err(|e| format!("{:?}", e.1))?;
        Ok(Self {
            file,
            info,
            config,
            fill: (
                FrameBuf::with_size(2, FLAC_BLOCK).map_err(|e| format!("{e:?}"))?,
                Context::new(BITS, 2, FLAC_BLOCK),
            ),
            pending: Vec::with_capacity(FLAC_BLOCK * 4),
            frame_no: 0,
        })
    }

    fn encode_block(&mut self, samples: &[i32]) -> Result<(), String> {
        self.fill
            .fill_interleaved(samples)
            .map_err(|e| format!("{e:?}"))?;
        let frame =
            flacenc::encode_fixed_size_frame(&self.config, &self.fill.0, self.frame_no, &self.info)
                .map_err(|e| format!("{e:?}"))?;
        self.info.update_frame_info(&frame);
        self.frame_no += 1;
        let mut sink = flacenc::bitsink::ByteSink::new();
        frame
            .write(&mut sink)
            .map_err(|_| "FLAC-Frame konnte nicht geschrieben werden".to_string())?;
        self.file
            .write_all(sink.as_slice())
            .map_err(|e| e.to_string())
    }

    fn push(&mut self, samples: &[i32]) -> Result<(), String> {
        self.pending.extend_from_slice(samples);
        let block = FLAC_BLOCK * 2;
        let mut offset = 0;
        while self.pending.len() - offset >= block {
            let chunk: Vec<i32> = self.pending[offset..offset + block].to_vec();
            self.encode_block(&chunk)?;
            offset += block;
        }
        self.pending.drain(..offset);
        Ok(())
    }

    fn finish(mut self) -> Result<(), String> {
        if !self.pending.is_empty() {
            let mut rest = std::mem::take(&mut self.pending);
            // FLAC requires at least 16 samples per block.
            if rest.len() < 32 {
                rest.resize(32, 0);
            }
            self.encode_block(&rest)?;
        }
        let md5 = self.fill.1.md5_digest();
        let total = self.fill.1.total_samples();
        let mut info = self.info.clone();
        info.set_md5_digest(&md5);
        info.set_total_samples(total);
        let bytes = flac_header_bytes(&Stream::with_stream_info(info))?;
        self.file.flush().map_err(|e| e.to_string())?;
        let mut f = self.file.into_inner().map_err(|e| e.to_string())?;
        f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        f.write_all(&bytes).map_err(|e| e.to_string())?;
        f.flush().map_err(|e| e.to_string())
    }
}

impl Sink {
    fn create(path: &PathBuf, format: RecordFormat, sr: u32) -> Result<Self, String> {
        match format {
            RecordFormat::Wav => {
                let spec = hound::WavSpec {
                    channels: 2,
                    sample_rate: sr,
                    bits_per_sample: BITS as u16,
                    sample_format: hound::SampleFormat::Int,
                };
                hound::WavWriter::create(path, spec)
                    .map(Sink::Wav)
                    .map_err(|e| e.to_string())
            }
            RecordFormat::Flac => FlacWriter::create(path, sr).map(|w| Sink::Flac(Box::new(w))),
        }
    }

    fn write(&mut self, samples: &[f32], scratch: &mut Vec<i32>) -> Result<(), String> {
        scratch.clear();
        scratch.extend(
            samples
                .iter()
                .map(|s| (s.clamp(-1.0, 1.0) * SCALE).round() as i32),
        );
        match self {
            Sink::Wav(w) => {
                for &v in scratch.iter() {
                    w.write_sample(v).map_err(|e| e.to_string())?;
                }
                Ok(())
            }
            Sink::Flac(f) => f.push(scratch),
        }
    }

    fn finish(self) -> Result<(), String> {
        match self {
            Sink::Wav(w) => w.finalize().map_err(|e| e.to_string()),
            Sink::Flac(f) => f.finish(),
        }
    }
}

fn worker(
    rx: Receiver<Msg>,
    mut source: Consumer<f32>,
    info: Arc<Mutex<RecorderInfo>>,
    shared: Arc<Shared>,
) {
    let mut sink: Option<(Sink, PathBuf)> = None;
    let mut buf: Vec<f32> = Vec::with_capacity(1 << 16);
    let mut scratch: Vec<i32> = Vec::with_capacity(1 << 16);
    let set_error = |e: String| {
        tracing::error!("Aufnahme: {e}");
        if let Ok(mut i) = info.lock() {
            i.error = Some(e);
        }
    };
    loop {
        let msg = rx.recv_timeout(Duration::from_millis(15));
        // Drain whatever the audio thread produced.
        buf.clear();
        while let Ok(v) = source.pop() {
            buf.push(v);
            if buf.len() >= 1 << 16 {
                break;
            }
        }
        if let Some((s, _)) = sink.as_mut() {
            if let Err(e) = s.write(&buf, &mut scratch) {
                set_error(e);
                shared.master.recording.set(false);
                sink = None;
            }
        }
        match msg {
            Ok(Msg::Start {
                path,
                format,
                sample_rate,
            }) => {
                if let Some((s, p)) = sink.take() {
                    let _ = s.finish();
                    if let Ok(mut i) = info.lock() {
                        i.last_file = Some(p);
                    }
                }
                // Discard stale samples.
                while source.pop().is_ok() {}
                match Sink::create(&path, format, sample_rate) {
                    Ok(s) => {
                        tracing::info!("Aufnahme gestartet: {}", path.display());
                        if let Ok(mut i) = info.lock() {
                            i.current = Some(path.clone());
                            i.error = None;
                        }
                        sink = Some((s, path));
                        shared.master.rec_frames.set(0);
                        shared.master.rec_dropped.set(0);
                        shared.master.recording.set(true);
                    }
                    Err(e) => set_error(e),
                }
            }
            Ok(Msg::Stop) => {
                shared.master.recording.set(false);
                std::thread::sleep(Duration::from_millis(30));
                buf.clear();
                while let Ok(v) = source.pop() {
                    buf.push(v);
                }
                if let Some((mut s, p)) = sink.take() {
                    let r = s.write(&buf, &mut scratch).and_then(|_| s.finish());
                    match r {
                        Ok(()) => tracing::info!("Aufnahme gespeichert: {}", p.display()),
                        Err(e) => set_error(e),
                    }
                    if let Ok(mut i) = info.lock() {
                        i.current = None;
                        i.last_file = Some(p);
                    }
                }
            }
            Ok(Msg::NewSource(c)) => source = c,
            Ok(Msg::Quit) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                shared.master.recording.set(false);
                if let Some((s, _)) = sink.take() {
                    let _ = s.finish();
                }
                return;
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
    }
}

impl Recorder {
    /// Spawn the writer thread.
    pub fn spawn(shared: Arc<Shared>, source: Consumer<f32>) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let info = Arc::new(Mutex::new(RecorderInfo::default()));
        let i2 = info.clone();
        let s2 = shared.clone();
        let thread = std::thread::Builder::new()
            .name("cratedeck-recorder".into())
            .spawn(move || worker(rx, source, i2, s2))
            .ok();
        Self {
            tx,
            info,
            shared,
            thread,
        }
    }

    /// Start recording into `path`.
    pub fn start(&self, path: PathBuf, format: RecordFormat, sample_rate: u32) {
        let _ = self.tx.send(Msg::Start {
            path,
            format,
            sample_rate,
        });
    }

    /// Stop and finalise the file.
    pub fn stop(&self) {
        let _ = self.tx.send(Msg::Stop);
    }

    /// Replace the sample source after the audio stream was rebuilt.
    pub fn set_source(&self, c: Consumer<f32>) {
        let _ = self.tx.send(Msg::NewSource(c));
    }

    /// Is a recording running?
    pub fn is_recording(&self) -> bool {
        self.shared.master.recording.get()
    }

    /// Snapshot of the recorder state.
    pub fn info(&self) -> RecorderInfo {
        self.info.lock().map(|i| i.clone()).unwrap_or_default()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(format: RecordFormat) -> PathBuf {
        let shared = Arc::new(Shared::new());
        let (mut tx, rx) = rtrb::RingBuffer::new(1 << 18);
        let rec = Recorder::spawn(shared.clone(), rx);
        let dir = std::env::temp_dir().join("cratedeck_rec_test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("t.{}", format.extension()));
        rec.start(path.clone(), format, 44_100);
        for _ in 0..200 {
            if shared.master.recording.get() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(shared.master.recording.get());
        for i in 0..44_100 {
            let s = (i as f32 * 0.05).sin() * 0.5;
            while tx.push(s).is_err() {
                std::thread::sleep(Duration::from_millis(1));
            }
            while tx.push(-s).is_err() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        std::thread::sleep(Duration::from_millis(60));
        rec.stop();
        drop(rec);
        path
    }

    #[test]
    fn writes_wav() {
        let p = record(RecordFormat::Wav);
        let r = hound::WavReader::open(&p).unwrap();
        assert_eq!(r.spec().channels, 2);
        assert_eq!(r.duration(), 44_100);
    }

    #[test]
    fn writes_decodable_flac() {
        let p = record(RecordFormat::Flac);
        let (samples, sr) = crate::track::decode_native(&p, None).unwrap();
        assert_eq!(sr, 44_100);
        // The final FLAC block is zero-padded to the block size (< 0.1 s).
        assert!(samples.len() >= 44_100 * 2 && samples.len() <= (44_100 + FLAC_BLOCK) * 2);
        assert!((samples[200] - (100.0f32 * 0.05).sin() * 0.5).abs() < 1e-3);
    }
}
