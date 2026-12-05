//! Track decoding (symphonia) and resampling (rubato) into RAM.
//!
//! **Architecture note.** Instead of streaming through a small ring buffer,
//! a loader thread decodes the whole track into memory at the engine sample
//! rate before it is handed to a deck. This is what most DJ applications do:
//! jumps, hot cues, loops and reverse play need random access with zero
//! latency, and a 6-minute stereo track is only ~130 MB of `f32` at worst…
//! typically ~60 MB. The audio callback still never touches the disk or the
//! decoder; it only reads from an `Arc<TrackBuffer>` handed over through a
//! lock-free queue.

use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rubato::{FftFixedIn, Resampler};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Errors from loading a track.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    /// File could not be opened.
    #[error("Datei konnte nicht geöffnet werden: {0}")]
    Io(#[from] std::io::Error),
    /// Unsupported or broken format.
    #[error("Format nicht unterstützt oder beschädigt: {0}")]
    Format(String),
    /// Loading was cancelled.
    #[error("abgebrochen")]
    Cancelled,
    /// The file has no content.
    #[error("Datei ist leer (0 Byte)")]
    Empty,
    /// Longer than [`MAX_DURATION_SECS`].
    #[error("Datei ist zu lang ({0:.0} min, höchstens 120 min)")]
    TooLong(f64),
    /// The decoder crashed on this file.
    #[error("Datei beschädigt – der Decoder ist ausgestiegen")]
    Crashed,
}

/// A fully decoded track: interleaved stereo `f32` at the engine sample rate.
#[derive(Debug)]
pub struct TrackBuffer {
    /// Library id (or a synthetic id for demo/dropped files).
    pub id: u64,
    /// Interleaved stereo samples.
    pub samples: Vec<f32>,
    /// Sample rate of `samples`.
    pub sample_rate: u32,
}

impl TrackBuffer {
    /// Wrap already decoded interleaved stereo samples.
    pub fn new(id: u64, samples: Vec<f32>, sample_rate: u32) -> Self {
        Self {
            id,
            samples,
            sample_rate,
        }
    }

    /// Number of stereo frames.
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    /// Duration in seconds.
    pub fn duration(&self) -> f64 {
        self.frames() as f64 / self.sample_rate.max(1) as f64
    }

    /// Read one frame (zero outside the track).
    #[inline]
    pub fn frame(&self, i: isize) -> [f32; 2] {
        if i < 0 {
            return [0.0; 2];
        }
        let i = i as usize * 2;
        if i + 1 >= self.samples.len() {
            [0.0; 2]
        } else {
            [self.samples[i], self.samples[i + 1]]
        }
    }
}

/// Longest track that is loaded (tracks are kept in memory: two hours of
/// stereo at 48 kHz are about 2.8 GB).
pub const MAX_DURATION_SECS: f64 = 2.0 * 3600.0;

/// Decode a file to interleaved stereo at its native rate.
/// Returns `(samples, sample_rate)`. Empty, broken and overlong files fail
/// with a readable error; a panicking decoder is caught.
pub fn decode_native(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<(Vec<f32>, u32), DecodeError> {
    decode_limited(path, cancel, MAX_DURATION_SECS)
}

/// [`decode_native`] with a length limit in seconds.
pub fn decode_limited(
    path: &Path,
    cancel: Option<&AtomicBool>,
    max_secs: f64,
) -> Result<(Vec<f32>, u32), DecodeError> {
    if std::fs::metadata(path)?.len() == 0 {
        return Err(DecodeError::Empty);
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        decode_inner(path, cancel, max_secs, 0.0, None).map(|(s, r, _)| (s, r))
    }))
    .unwrap_or(Err(DecodeError::Crashed))
}

/// Decode `len_secs` seconds from about `start_secs` (seeking, so it is
/// fast at any position – for the library preview). Returns `(samples,
/// sample_rate, actual_start_secs)`.
pub fn decode_segment(
    path: &Path,
    start_secs: f64,
    len_secs: f64,
) -> Result<(Vec<f32>, u32, f64), DecodeError> {
    if std::fs::metadata(path)?.len() == 0 {
        return Err(DecodeError::Empty);
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        decode_inner(
            path,
            None,
            MAX_DURATION_SECS,
            start_secs.max(0.0),
            Some(len_secs),
        )
    }))
    .unwrap_or(Err(DecodeError::Crashed))
}

fn decode_inner(
    path: &Path,
    cancel: Option<&AtomicBool>,
    max_secs: f64,
    start_secs: f64,
    len_secs: Option<f64>,
) -> Result<(Vec<f32>, u32, f64), DecodeError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(|e| DecodeError::Format(e.to_string()))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| DecodeError::Format("keine Audiospur gefunden".into()))?
        .clone();
    let track_id = track.id;
    let mut sample_rate = track.codec_params.sample_rate.unwrap_or(44_100);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| DecodeError::Format(e.to_string()))?;
    // Known length: refuse overlong files before decoding anything.
    if let Some(n) = track.codec_params.n_frames {
        let secs = n as f64 / sample_rate.max(1) as f64;
        if secs > max_secs {
            return Err(DecodeError::TooLong(secs / 60.0));
        }
    }
    // Segment: seek close to the start (coarse; the real start is returned).
    let time_base = track.codec_params.time_base;
    let mut actual_start = 0.0;
    if start_secs > 0.0 {
        let to = symphonia::core::formats::SeekTo::Time {
            time: symphonia::core::units::Time::from(start_secs),
            track_id: Some(track_id),
        };
        match format.seek(symphonia::core::formats::SeekMode::Coarse, to) {
            Ok(s) => {
                actual_start = match time_base {
                    Some(tb) => {
                        let t = tb.calc_time(s.actual_ts);
                        t.seconds as f64 + t.frac
                    }
                    None => s.actual_ts as f64 / sample_rate.max(1) as f64,
                };
                decoder.reset();
            }
            Err(_) => actual_start = 0.0,
        }
    }
    let estimate = track
        .codec_params
        .n_frames
        .map(|n| n as usize * 2)
        .unwrap_or(0);
    let estimate = match len_secs {
        Some(l) => (l * sample_rate as f64) as usize * 2 + 8192,
        None => estimate,
    };
    let mut out: Vec<f32> = Vec::with_capacity(estimate);
    let mut sbuf: Option<SampleBuffer<f32>> = None;
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(DecodeError::Cancelled);
        }
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymError::ResetRequired) => break,
            Err(e) => {
                if out.is_empty() {
                    return Err(DecodeError::Format(e.to_string()));
                }
                break;
            }
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymError::DecodeError(_)) => continue,
            Err(SymError::IoError(_)) => continue,
            Err(e) => return Err(DecodeError::Format(e.to_string())),
        };
        let spec = *decoded.spec();
        sample_rate = spec.rate;
        if let Some(l) = len_secs {
            if out.len() as f64 / 2.0 >= l * sample_rate.max(1) as f64 {
                break;
            }
        }
        if out.len() as f64 / 2.0 > max_secs * sample_rate.max(1) as f64 {
            return Err(DecodeError::TooLong(
                out.len() as f64 / 2.0 / sample_rate.max(1) as f64 / 60.0,
            ));
        }
        let channels = spec.channels.count().max(1);
        let need = decoded.capacity() as u64;
        if sbuf
            .as_ref()
            .is_none_or(|b| (b.capacity() as u64) < need * channels as u64)
        {
            sbuf = Some(SampleBuffer::<f32>::new(need, spec));
        }
        let buf = sbuf.as_mut().expect("sample buffer");
        buf.copy_interleaved_ref(decoded);
        let s = buf.samples();
        match channels {
            1 => {
                for &v in s {
                    out.push(v);
                    out.push(v);
                }
            }
            2 => out.extend_from_slice(s),
            n => {
                for f in s.chunks_exact(n) {
                    out.push(f[0]);
                    out.push(f[1]);
                }
            }
        }
    }
    if out.is_empty() {
        return Err(DecodeError::Format("keine Audiodaten".into()));
    }
    Ok((out, sample_rate, actual_start))
}

/// Resample interleaved stereo from `from` Hz to `to` Hz.
pub fn resample_stereo(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let chunk = 4096;
    let mut rs = match FftFixedIn::<f32>::new(from as usize, to as usize, chunk, 2, 2) {
        Ok(r) => r,
        Err(_) => return linear_resample(input, from, to),
    };
    let frames = input.len() / 2;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for f in input.as_chunks::<2>().0 {
        left.push(f[0]);
        right.push(f[1]);
    }
    let expected = (frames as f64 * to as f64 / from as f64).round() as usize;
    let delay = rs.output_delay();
    let mut out_l = Vec::with_capacity(expected + delay + chunk * 2);
    let mut out_r = Vec::with_capacity(expected + delay + chunk * 2);
    let mut pos = 0;
    while pos < frames {
        let need = rs.input_frames_next();
        if pos + need > frames {
            break;
        }
        match rs.process(&[&left[pos..pos + need], &right[pos..pos + need]], None) {
            Ok(o) => {
                out_l.extend_from_slice(&o[0]);
                out_r.extend_from_slice(&o[1]);
            }
            Err(_) => return linear_resample(input, from, to),
        }
        pos += need;
    }
    // Remaining input plus flushing the filter delay.
    let rest_l = &left[pos..];
    let rest_r = &right[pos..];
    if let Ok(o) = rs.process_partial(Some(&[rest_l, rest_r]), None) {
        out_l.extend_from_slice(&o[0]);
        out_r.extend_from_slice(&o[1]);
    }
    while out_l.len() < expected + delay {
        match rs.process_partial::<&[f32]>(None, None) {
            Ok(o) if !o[0].is_empty() => {
                out_l.extend_from_slice(&o[0]);
                out_r.extend_from_slice(&o[1]);
            }
            _ => break,
        }
    }
    let end = (delay + expected).min(out_l.len());
    let start = delay.min(end);
    let mut out = Vec::with_capacity((end - start) * 2);
    for i in start..end {
        out.push(out_l[i]);
        out.push(out_r[i]);
    }
    out
}

fn linear_resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    let frames = input.len() / 2;
    let n = (frames as f64 * to as f64 / from as f64) as usize;
    let step = from as f64 / to as f64;
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let p = i as f64 * step;
        let j = p as usize;
        let t = (p - j as f64) as f32;
        for ch in 0..2 {
            let a = input.get(j * 2 + ch).copied().unwrap_or(0.0);
            let b = input.get((j + 1) * 2 + ch).copied().unwrap_or(a);
            out.push(a + (b - a) * t);
        }
    }
    out
}

/// Decode a file and convert it to the engine sample rate.
pub fn load_track(
    id: u64,
    path: &Path,
    engine_rate: u32,
    cancel: Option<&AtomicBool>,
) -> Result<TrackBuffer, DecodeError> {
    let (samples, rate) = decode_native(path, cancel)?;
    let samples = resample_stereo(&samples, rate, engine_rate);
    Ok(TrackBuffer::new(id, samples, engine_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_is_decoded_from_the_middle_quickly() {
        let dir = std::env::temp_dir().join(format!("cratedeck_seg_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("six_minutes.wav");
        let sr = 44_100u32;
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: sr,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        // The value encodes the second, so the start can be checked.
        for i in 0..(sr as usize * 360) {
            let v = ((i / sr as usize) as i16) * 50;
            w.write_sample(v).unwrap();
            w.write_sample(v).unwrap();
        }
        w.finalize().unwrap();
        let t = std::time::Instant::now();
        let (s, rate, start) = decode_segment(&path, 108.0, 90.0).unwrap();
        let ms = t.elapsed().as_millis();
        assert_eq!(rate, sr);
        assert!((start - 108.0).abs() < 1.0, "start {start}");
        let frames = s.len() / 2;
        assert!(
            frames >= 90 * sr as usize && frames < 92 * sr as usize,
            "{frames}"
        );
        let second = (s[0] * 32_768.0 / 50.0).round() as i64;
        assert!(
            (second - start.floor() as i64).abs() <= 1,
            "{second} vs {start}"
        );
        if !cfg!(debug_assertions) {
            assert!(ms < 150, "preview start {ms} ms");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resample_keeps_length_and_pitch() {
        let from = 44_100;
        let to = 48_000;
        let n = from as usize * 2;
        let mut input = Vec::with_capacity(n * 2);
        for i in 0..n {
            let s = (std::f32::consts::TAU * 1000.0 * i as f32 / from as f32).sin() * 0.5;
            input.push(s);
            input.push(s);
        }
        let out = resample_stereo(&input, from, to);
        let frames = out.len() / 2;
        assert!((frames as i64 - (to as i64 * 2)).abs() < 64, "{frames}");
        // Count zero crossings → frequency stays 1 kHz.
        let mut zc = 0;
        for i in 1..frames {
            if out[(i - 1) * 2] <= 0.0 && out[i * 2] > 0.0 {
                zc += 1;
            }
        }
        let f = zc as f32 / (frames as f32 / to as f32);
        assert!((f - 1000.0).abs() < 5.0, "{f}");
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cratedeck_broken_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn wav(path: &std::path::Path, secs: f32) {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 8_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..(secs * 16_000.0) as usize {
            w.write_sample(((i as f32 * 0.05).sin() * 8_000.0) as i16)
                .unwrap();
        }
        w.finalize().unwrap();
    }

    #[test]
    fn broken_files_fail_with_a_readable_error_and_never_hang() {
        let t0 = std::time::Instant::now();
        // 0 bytes.
        let p = tmp("empty.mp3");
        std::fs::write(&p, b"").unwrap();
        assert!(matches!(
            load_track(1, &p, 48_000, None),
            Err(DecodeError::Empty)
        ));
        // Random bytes with an MP3 name (pseudo-random, reproducible).
        let mut x = 0x2545_f491u32;
        let junk: Vec<u8> = (0..200_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let p = tmp("junk.mp3");
        std::fs::write(&p, &junk).unwrap();
        assert!(load_track(1, &p, 48_000, None).is_err(), "junk mp3");
        // A FLAC header followed by garbage.
        let mut flac = b"fLaC".to_vec();
        flac.extend_from_slice(&junk[..50_000]);
        let p = tmp("broken.flac");
        std::fs::write(&p, &flac).unwrap();
        let e = load_track(1, &p, 48_000, None).expect_err("broken flac");
        assert!(!e.to_string().is_empty());
        // A cut-off WAV plays what is there.
        let p = tmp("cut.wav");
        wav(&p, 3.0);
        let bytes = std::fs::read(&p).unwrap();
        std::fs::write(&p, &bytes[..bytes.len() / 2]).unwrap();
        let t = load_track(1, &p, 8_000, None).expect("truncated wav loads its first half");
        assert!((t.duration() - 1.5).abs() < 0.1, "{}", t.duration());
        // Too long (limit lowered for the test: 2 s).
        let p = tmp("long.wav");
        wav(&p, 3.0);
        assert!(matches!(
            decode_limited(&p, None, 2.0),
            Err(DecodeError::TooLong(_))
        ));
        assert!(decode_limited(&p, None, 4.0).is_ok());
        assert!(t0.elapsed().as_secs() < 20, "took {:?}", t0.elapsed());
    }

    #[test]
    fn decodes_wav_written_by_hound() {
        let dir = std::env::temp_dir().join("cratedeck_test_decode");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 22_050,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..22_050 {
            w.write_sample(((i as f32 * 0.1).sin() * 10_000.0) as i16)
                .unwrap();
        }
        w.finalize().unwrap();
        let t = load_track(1, &path, 44_100, None).unwrap();
        assert!((t.duration() - 1.0).abs() < 0.01, "{}", t.duration());
        assert_eq!(t.sample_rate, 44_100);
    }
}

/// Separated stems of a track (interleaved stereo `i16`, same length and
/// sample rate as the [`TrackBuffer`]). The fourth stem ("melody") is the
/// residual `original − vocals − drums − bass`, computed during playback.
#[derive(Debug)]
pub struct StemBuffers {
    /// Track the stems belong to.
    pub track_id: u64,
    /// Vocals.
    pub vocals: Vec<i16>,
    /// Drums.
    pub drums: Vec<i16>,
    /// Bass.
    pub bass: Vec<i16>,
}

impl StemBuffers {
    /// Read one frame of a stem (zero outside).
    #[inline]
    pub fn frame(buf: &[i16], i: isize) -> [f32; 2] {
        if i < 0 {
            return [0.0; 2];
        }
        let i = i as usize * 2;
        if i + 1 >= buf.len() {
            [0.0; 2]
        } else {
            const S: f32 = 1.0 / 32_768.0;
            [buf[i] as f32 * S, buf[i + 1] as f32 * S]
        }
    }
}

/// Anything the audio thread hands back to be freed elsewhere.
#[derive(Debug)]
pub enum Garbage {
    /// A replaced track.
    Track(Arc<TrackBuffer>),
    /// Replaced stems.
    Stems(Arc<StemBuffers>),
    /// A replaced sampler sample.
    Sample(Arc<crate::sampler::SampleBuffer>),
    /// A replaced beatgrid.
    Grid(Arc<analysis::grid::BeatGrid>),
    /// A finished library preview.
    Preview(Arc<crate::preview::PreviewBuffer>),
}
