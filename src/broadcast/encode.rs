//! Encoders for the stream: Ogg Opus (pure Rust `opus-rs`) and MP3 (LAME,
//! compiled from bundled sources), with resampling from the engine rate.
//! Runs on the sender thread only.

use std::mem::MaybeUninit;

use mp3lame_encoder::{Bitrate, Builder, FlushNoGap, InterleavedPcm, Quality};
use opus_rs::{Application, OpusEncoder, Signal};
use rubato::{FftFixedIn, Resampler};

use super::ogg::{self, PageWriter};

/// Stream format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Format {
    /// Ogg Opus (48 kHz).
    #[default]
    Opus,
    /// MP3.
    Mp3,
}

impl Format {
    /// HTTP content type.
    pub fn content_type(self) -> &'static str {
        match self {
            Format::Opus => "audio/ogg",
            Format::Mp3 => "audio/mpeg",
        }
    }

    /// Bitrates offered (kbit/s).
    pub fn bitrates(self) -> &'static [u32] {
        match self {
            Format::Opus => &[64, 96, 128, 160, 192, 256],
            Format::Mp3 => &[128, 160, 192, 256, 320],
        }
    }

    /// Sample rates offered. Opus codes stereo music at 48 kHz.
    pub fn sample_rates(self) -> &'static [u32] {
        match self {
            Format::Opus => &[48_000],
            Format::Mp3 => &[44_100, 48_000],
        }
    }

    /// The nearest allowed bitrate and rate.
    pub fn clamp(self, kbps: u32, rate: u32) -> (u32, u32) {
        let near = |list: &[u32], v: u32| {
            *list
                .iter()
                .min_by_key(|x| x.abs_diff(v))
                .unwrap_or(&list[0])
        };
        (near(self.bitrates(), kbps), near(self.sample_rates(), rate))
    }
}

/// Opus frame: 20 ms at 48 kHz.
const OPUS_FRAME: usize = 960;
/// Frames per Ogg page (100 ms).
const PACKETS_PER_PAGE: usize = 5;

/// A stream encoder. Output is appended to `out`.
pub trait StreamEncoder: Send {
    /// Encode interleaved stereo at the encoder's rate.
    fn encode(&mut self, pcm: &[f32], out: &mut Vec<u8>) -> Result<(), String>;
    /// Metadata changed: write whatever the format needs into the stream
    /// (Ogg chains a new logical stream; MP3 uses the server's admin
    /// interface instead and ignores this).
    fn set_title(&mut self, title: &str, out: &mut Vec<u8>) -> Result<(), String>;
    /// Last bytes.
    fn finish(&mut self, out: &mut Vec<u8>) -> Result<(), String>;
}

/// Ogg Opus.
pub struct OpusStream {
    enc: OpusEncoder,
    pages: PageWriter,
    serial: u32,
    name: String,
    title: String,
    pending: Vec<f32>,
    packets: Vec<Vec<u8>>,
    granule: u64,
    pre_skip: u16,
    headers_written: bool,
}

impl OpusStream {
    /// New stream at `kbps`.
    pub fn new(kbps: u32, serial: u32, station: &str) -> Result<Self, String> {
        let mut enc = OpusEncoder::new(48_000, 2, Application::Audio).map_err(str::to_string)?;
        enc.bitrate_bps = kbps as i32 * 1000;
        enc.complexity = 10;
        enc.use_cbr = false;
        enc.set_signal(Signal::Music);
        let pre_skip = enc.lookahead() as u16;
        Ok(Self {
            enc,
            pages: PageWriter::new(serial),
            serial,
            name: station.to_string(),
            title: String::new(),
            pending: Vec::with_capacity(OPUS_FRAME * 4),
            packets: Vec::with_capacity(PACKETS_PER_PAGE),
            granule: pre_skip as u64,
            pre_skip,
            headers_written: false,
        })
    }

    fn headers(&mut self, out: &mut Vec<u8>) {
        if self.headers_written {
            return;
        }
        self.headers_written = true;
        let head = ogg::opus_head(2, self.pre_skip, 48_000);
        self.pages.page(out, &[&head], 0, ogg::BOS);
        let mut comments: Vec<(&str, &str)> = Vec::new();
        if !self.title.is_empty() {
            // "Artist – Title" as one TITLE; players show it as it is.
            comments.push(("TITLE", &self.title));
        }
        if !self.name.is_empty() {
            comments.push(("ORGANIZATION", &self.name));
        }
        let tags = ogg::opus_tags(concat!("CrateDeck ", env!("CARGO_PKG_VERSION")), &comments);
        self.pages.page(out, &[&tags], 0, 0);
    }

    fn flush_page(&mut self, out: &mut Vec<u8>, flags: u8) {
        if self.packets.is_empty() && flags == 0 {
            return;
        }
        let refs: Vec<&[u8]> = self.packets.iter().map(|p| p.as_slice()).collect();
        self.pages.page(out, &refs, self.granule, flags);
        self.packets.clear();
    }

    fn frame(&mut self, pcm: &[f32], out: &mut Vec<u8>) -> Result<(), String> {
        let mut buf = vec![0u8; 4000];
        let n = self
            .enc
            .encode(pcm, OPUS_FRAME, &mut buf)
            .map_err(str::to_string)?;
        buf.truncate(n);
        self.granule += OPUS_FRAME as u64;
        self.packets.push(buf);
        if self.packets.len() >= PACKETS_PER_PAGE {
            self.flush_page(out, 0);
        }
        Ok(())
    }
}

impl StreamEncoder for OpusStream {
    fn encode(&mut self, pcm: &[f32], out: &mut Vec<u8>) -> Result<(), String> {
        self.headers(out);
        self.pending.extend_from_slice(pcm);
        let size = OPUS_FRAME * 2;
        let mut at = 0;
        while self.pending.len() - at >= size {
            let frame: Vec<f32> = self.pending[at..at + size].to_vec();
            self.frame(&frame, out)?;
            at += size;
        }
        self.pending.drain(..at);
        Ok(())
    }

    fn set_title(&mut self, title: &str, out: &mut Vec<u8>) -> Result<(), String> {
        if title == self.title {
            return Ok(());
        }
        self.title = title.to_string();
        if !self.headers_written {
            return Ok(()); // goes into the first headers
        }
        // End the running logical stream and chain a new one.
        self.flush_page(out, ogg::EOS);
        self.serial = self.serial.wrapping_add(1);
        self.pages = PageWriter::new(self.serial);
        self.granule = self.pre_skip as u64;
        self.headers_written = false;
        self.headers(out);
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        self.headers(out);
        if !self.pending.is_empty() {
            let mut rest = std::mem::take(&mut self.pending);
            rest.resize(OPUS_FRAME * 2, 0.0);
            self.frame(&rest, out)?;
        }
        self.flush_page(out, ogg::EOS);
        Ok(())
    }
}

/// MP3 (constant bitrate).
pub struct Mp3Stream {
    enc: mp3lame_encoder::Encoder,
}

fn lame_bitrate(kbps: u32) -> Bitrate {
    match kbps {
        0..=128 => Bitrate::Kbps128,
        129..=160 => Bitrate::Kbps160,
        161..=192 => Bitrate::Kbps192,
        193..=256 => Bitrate::Kbps256,
        _ => Bitrate::Kbps320,
    }
}

impl Mp3Stream {
    /// New stream at `kbps` and `rate`.
    pub fn new(kbps: u32, rate: u32) -> Result<Self, String> {
        let e = |x: mp3lame_encoder::BuildError| format!("LAME: {x}");
        let mut b = Builder::new().ok_or("LAME: kein Speicher")?;
        b.set_num_channels(2).map_err(e)?;
        b.set_sample_rate(rate).map_err(e)?;
        b.set_brate(lame_bitrate(kbps)).map_err(e)?;
        b.set_quality(Quality::Good).map_err(e)?;
        b.set_to_write_vbr_tag(false).map_err(e)?;
        Ok(Self {
            enc: b.build().map_err(e)?,
        })
    }

    fn append(
        out: &mut Vec<u8>,
        need: usize,
        f: impl FnOnce(&mut [MaybeUninit<u8>]) -> Result<usize, mp3lame_encoder::EncodeError>,
    ) -> Result<(), String> {
        let mut buf: Vec<MaybeUninit<u8>> = vec![MaybeUninit::uninit(); need];
        let n = f(&mut buf).map_err(|e| format!("LAME: {e}"))?;
        // SAFETY: LAME initialised the first `n` bytes.
        out.extend(buf[..n].iter().map(|b| unsafe { b.assume_init() }));
        Ok(())
    }
}

impl StreamEncoder for Mp3Stream {
    fn encode(&mut self, pcm: &[f32], out: &mut Vec<u8>) -> Result<(), String> {
        // LAME's documented worst case.
        let need = pcm.len() / 2 * 5 / 4 + 7200;
        Self::append(out, need, |b| self.enc.encode(InterleavedPcm(pcm), b))
    }

    fn set_title(&mut self, _title: &str, _out: &mut Vec<u8>) -> Result<(), String> {
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        Self::append(out, 7200, |b| self.enc.flush::<FlushNoGap>(b))
    }
}

/// An encoder for `format`.
pub fn create(
    format: Format,
    kbps: u32,
    rate: u32,
    serial: u32,
    station: &str,
) -> Result<Box<dyn StreamEncoder>, String> {
    Ok(match format {
        Format::Opus => Box::new(OpusStream::new(kbps, serial, station)?),
        Format::Mp3 => Box::new(Mp3Stream::new(kbps, rate)?),
    })
}

/// Stereo sample rate conversion in blocks of any size.
pub struct Convert {
    rs: Option<FftFixedIn<f32>>,
    pending: [Vec<f32>; 2],
}

const CHUNK: usize = 1024;

impl Convert {
    /// From `from` Hz to `to` Hz.
    pub fn new(from: u32, to: u32) -> Result<Self, String> {
        let rs = (from != to)
            .then(|| FftFixedIn::new(from as usize, to as usize, CHUNK, 2, 2))
            .transpose()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            rs,
            pending: [Vec::new(), Vec::new()],
        })
    }

    /// Convert interleaved stereo, appending to `out`.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<(), String> {
        let Some(rs) = self.rs.as_mut() else {
            out.extend_from_slice(input);
            return Ok(());
        };
        for f in input.as_chunks::<2>().0 {
            self.pending[0].push(f[0]);
            self.pending[1].push(f[1]);
        }
        while self.pending[0].len() >= CHUNK {
            let chunk = [&self.pending[0][..CHUNK], &self.pending[1][..CHUNK]];
            let r = rs.process(&chunk, None).map_err(|e| e.to_string())?;
            for (l, rr) in r[0].iter().zip(r[1].iter()) {
                out.push(*l);
                out.push(*rr);
            }
            self.pending[0].drain(..CHUNK);
            self.pending[1].drain(..CHUNK);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus_rs::OpusDecoder;

    fn tone(frames: usize, rate: f32) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let t = i as f32 / rate;
                let l = 0.4 * (std::f32::consts::TAU * 440.0 * t).sin();
                let r = 0.3 * (std::f32::consts::TAU * 880.0 * t).sin();
                [l, r]
            })
            .collect()
    }

    fn rms(v: impl Iterator<Item = f32>) -> f32 {
        let (mut s, mut n) = (0.0, 0);
        for x in v {
            s += x * x;
            n += 1;
        }
        (s / n.max(1) as f32).sqrt()
    }

    /// A test player: reads our Ogg stream back and decodes the packets.
    fn decode(stream: &[u8]) -> (Vec<f32>, usize, Vec<String>) {
        let pages = ogg::parse(stream);
        let mut pcm = Vec::new();
        let mut chains = 0;
        let mut titles = Vec::new();
        let mut dec = OpusDecoder::new(48_000, 2).unwrap();
        for p in &pages {
            for pk in &p.packets {
                if pk.starts_with(b"OpusHead") {
                    chains += 1;
                } else if pk.starts_with(b"OpusTags") {
                    let s = String::from_utf8_lossy(pk).to_string();
                    if let Some(i) = s.find("TITLE=") {
                        titles.push(s[i + 6..].split('\u{0}').next().unwrap_or("").to_string());
                    }
                } else {
                    let mut buf = vec![0.0f32; 5760 * 2];
                    let n = dec.decode(pk, 5760, &mut buf).unwrap();
                    pcm.extend_from_slice(&buf[..n * 2]);
                }
            }
        }
        (pcm, chains, titles)
    }

    #[test]
    fn opus_stream_decodes_with_the_same_length_and_level() {
        let mut e = OpusStream::new(128, 100, "Radio").unwrap();
        let input = tone(48_000 * 2, 48_000.0);
        let mut out = Vec::new();
        e.set_title("Erster Titel", &mut out).unwrap();
        e.encode(&input[..96_000], &mut out).unwrap();
        e.set_title("Zweiter – Titel", &mut out).unwrap();
        e.encode(&input[96_000..], &mut out).unwrap();
        e.finish(&mut out).unwrap();
        let (pcm, chains, titles) = decode(&out);
        assert_eq!(chains, 2, "a new logical stream per title");
        assert!(titles[0].contains("Erster") && titles[1].contains("Zweiter"));
        let frames = pcm.len() / 2;
        assert!((96_000..96_000 + 3 * 960).contains(&frames), "{frames}");
        // Level (the first 100 ms of a stream settles).
        let want = rms(input.iter().step_by(2).copied());
        let got = rms(pcm[9_600..90_000].iter().step_by(2).copied());
        assert!((got / want - 1.0).abs() < 0.1, "left {got} vs {want}");
        // About the requested bitrate (2 s ≈ 32 kB at 128 kbit/s).
        assert!((20_000..45_000).contains(&out.len()), "{}", out.len());
        let pages = ogg::parse(&out);
        assert_eq!(pages[0].flags, ogg::BOS);
        assert!(pages.iter().filter(|p| p.flags & ogg::EOS != 0).count() == 2);
        let last = pages.last().unwrap();
        assert!(last.flags & ogg::EOS != 0);
    }

    #[test]
    fn mp3_stream_has_frames_of_the_asked_bitrate() {
        let mut e = Mp3Stream::new(192, 44_100).unwrap();
        let mut out = Vec::new();
        for c in tone(44_100, 44_100.0).chunks(2048) {
            e.encode(c, &mut out).unwrap();
        }
        e.finish(&mut out).unwrap();
        // MPEG-1 layer III frame header with 192 kbit/s at 44.1 kHz.
        let at = out
            .windows(2)
            .position(|w| w[0] == 0xFF && w[1] & 0xE0 == 0xE0);
        let at = at.expect("a frame header");
        assert_eq!(out[at + 2] >> 4, 0b1011, "192 kbit/s");
        assert_eq!((out[at + 2] >> 2) & 3, 0, "44.1 kHz");
        // One second at 192 kbit/s is about 24 kB.
        assert!((20_000..32_000).contains(&out.len()), "{}", out.len());
    }

    #[test]
    fn resampling_keeps_length_and_limits_are_clamped() {
        let mut c = Convert::new(44_100, 48_000).unwrap();
        let mut out = Vec::new();
        for block in tone(44_100, 44_100.0).chunks(1000) {
            c.push(block, &mut out).unwrap();
        }
        let frames = out.len() / 2;
        assert!((46_500..=48_000).contains(&frames), "{frames}");
        assert_eq!(Format::Opus.clamp(1000, 44_100), (256, 48_000));
        assert_eq!(Format::Mp3.clamp(64, 22_050), (128, 44_100));
    }
}
