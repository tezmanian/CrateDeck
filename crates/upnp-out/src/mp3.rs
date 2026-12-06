//! A scanner for MPEG-1 Layer III frames (what LAME writes): counts valid
//! frames in a byte stream, to see that a stream is really MP3.

const BITRATES: [u32; 15] = [
    0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];
const RATES: [u32; 3] = [44_100, 48_000, 32_000];

/// Length in bytes of the frame starting with `h`, if it is a valid
/// MPEG-1 Layer III header.
pub fn frame_len(h: &[u8]) -> Option<usize> {
    if h.len() < 4 || h[0] != 0xFF || h[1] & 0xFE != 0xFA {
        return None; // sync, MPEG-1, Layer III
    }
    let br = BITRATES
        .get((h[2] >> 4) as usize)
        .copied()
        .filter(|b| *b > 0)?;
    let sr = RATES.get(((h[2] >> 2) & 3) as usize).copied()?;
    let pad = ((h[2] >> 1) & 1) as usize;
    Some((144 * br as usize * 1000) / sr as usize + pad)
}

/// A silent 320 kbit/s, 44.1 kHz frame (for tests and test streams).
pub fn silent_frame_320k() -> Vec<u8> {
    let mut f = vec![0u8; 1044];
    f[..4].copy_from_slice(&[0xFF, 0xFB, 0xE0, 0x00]);
    f
}

/// Result of a scan.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Scan {
    /// Frames found one after the other.
    pub frames: usize,
    /// Times the frame chain broke (after the first sync).
    pub breaks: usize,
}

/// Walk the frames of `data`: after the first valid header each next frame
/// must start exactly after the previous one.
pub fn scan(data: &[u8]) -> Scan {
    let mut s = Scan::default();
    let mut i = 0;
    let mut in_chain = false;
    while i + 4 <= data.len() {
        match frame_len(&data[i..]) {
            Some(n) if i + n <= data.len() => {
                // A real frame chain: the next header is where it should be
                // (or the data ends).
                let next_ok = i + n + 4 > data.len() || frame_len(&data[i + n..]).is_some();
                if next_ok || !in_chain {
                    s.frames += 1;
                    in_chain = true;
                    i += n;
                    continue;
                }
                s.breaks += 1;
                in_chain = false;
                i += 1;
            }
            Some(_) => break, // a frame cut off by the end
            None => {
                if in_chain {
                    s.breaks += 1;
                    in_chain = false;
                }
                i += 1;
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_length_of_a_320k_frame() {
        assert_eq!(frame_len(&[0xFF, 0xFB, 0xE0, 0x00]), Some(1044));
        assert_eq!(frame_len(&[0xFF, 0xFB, 0xE2, 0x00]), Some(1045), "padding");
        assert_eq!(
            frame_len(&[0xFF, 0xFB, 0xF0, 0x00]),
            None,
            "bad bitrate index"
        );
        assert_eq!(frame_len(b"ICY "), None);
    }

    #[test]
    fn a_chain_of_frames_is_counted_and_junk_before_is_skipped() {
        let mut d = vec![1, 2, 3];
        for _ in 0..20 {
            d.extend(silent_frame_320k());
        }
        let s = scan(&d);
        assert_eq!(s.frames, 20);
        assert_eq!(s.breaks, 0);
        // A byte lost in the middle breaks the chain once.
        d.remove(5000);
        let s = scan(&d);
        assert!(s.breaks >= 1);
    }
}
