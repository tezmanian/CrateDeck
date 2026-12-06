//! Apple Lossless in its simplest legal form: the uncompressed ("escape")
//! frame. No encoder needed, any ALAC decoder reads it. 352 stereo frames
//! of 16 bit per packet.
//!
//! Frame layout (bits): element tag 001 (channel pair), instance tag 0000,
//! 12 bits unused, has-size 0, shift 00, escape 1 – then L and R of every
//! frame as 16-bit big endian, then the end tag 111, padded with zeros.

/// Frames per packet.
pub const FRAMES: usize = 352;

/// Header bits before the samples.
const HEADER_BITS: usize = 23;

struct BitWriter {
    out: Vec<u8>,
    bits: usize,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            out: Vec::with_capacity(FRAMES * 4 + 8),
            bits: 0,
        }
    }

    fn put(&mut self, value: u32, n: usize) {
        for i in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.out.push(0);
            }
            if value >> i & 1 == 1 {
                let last = self.out.len() - 1;
                self.out[last] |= 0x80 >> (self.bits % 8);
            }
            self.bits += 1;
        }
    }
}

/// One packet payload from interleaved stereo samples (`FRAMES` frames; a
/// shorter block is padded with silence).
pub fn encode(pcm: &[i16]) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.put(0b001, 3);
    w.put(0, 4);
    w.put(0, 12);
    w.put(0, 1);
    w.put(0, 2);
    w.put(1, 1);
    debug_assert_eq!(w.bits, HEADER_BITS);
    for i in 0..FRAMES * 2 {
        w.put(pcm.get(i).copied().unwrap_or(0) as u16 as u32, 16);
    }
    w.put(0b111, 3);
    w.out
}

/// Read an uncompressed frame back (tests, test receiver). `None` for
/// anything else.
pub fn decode(data: &[u8]) -> Option<Vec<i16>> {
    let bit =
        |i: usize| -> u32 { (data.get(i / 8).copied().unwrap_or(0) >> (7 - i % 8) & 1) as u32 };
    let get = |at: usize, n: usize| (0..n).fold(0u32, |v, k| v << 1 | bit(at + k));
    // Channel pair, escape flag set, no partial frame.
    if get(0, 3) != 1 || get(HEADER_BITS - 1, 1) != 1 || get(19, 1) != 0 {
        return None;
    }
    if data.len() * 8 < HEADER_BITS + FRAMES * 32 {
        return None;
    }
    Some(
        (0..FRAMES * 2)
            .map(|i| get(HEADER_BITS + i * 16, 16) as u16 as i16)
            .collect(),
    )
}

/// PCM payload: 16-bit big endian.
pub fn pcm_be(pcm: &[i16]) -> Vec<u8> {
    let mut v = Vec::with_capacity(pcm.len() * 2);
    for s in pcm {
        v.extend_from_slice(&s.to_be_bytes());
    }
    v
}

/// Back from big-endian PCM.
pub fn pcm_from_be(data: &[u8]) -> Vec<i16> {
    data.as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_be_bytes(*b))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal() -> Vec<i16> {
        (0..FRAMES * 2)
            .map(|i| ((i as f32 * 0.07).sin() * 20_000.0) as i16 ^ (i as i16 * 37))
            .collect()
    }

    #[test]
    fn an_uncompressed_frame_has_the_known_shape_and_round_trips() {
        let pcm = signal();
        let f = encode(&pcm);
        // 23 header bits + 1408 samples × 16 bit + 3 end bits, in bytes.
        assert_eq!(f.len(), (HEADER_BITS + FRAMES * 32 + 3).div_ceil(8));
        // 0x20 0x00 …: element tag 001, then zeros, escape flag in bit 22.
        assert_eq!(f[0], 0x20);
        assert_eq!(f[1], 0x00);
        assert_eq!(f[2] & 0xFE, 0x02);
        assert_eq!(decode(&f), Some(pcm));
        // Short blocks are padded.
        let d = decode(&encode(&[100, -100])).unwrap();
        assert_eq!((d[0], d[1], d[2], d.len()), (100, -100, 0, FRAMES * 2));
        assert!(decode(&[0x40, 0, 0]).is_none(), "not our frame form");
    }

    #[test]
    fn pcm_is_big_endian() {
        assert_eq!(pcm_be(&[1, -2]), vec![0, 1, 0xFF, 0xFE]);
        assert_eq!(pcm_from_be(&pcm_be(&signal())), signal());
    }
}
