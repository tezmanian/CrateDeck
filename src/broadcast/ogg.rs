//! Ogg pages and the two Opus header packets (RFC 3533, RFC 7845). Only
//! what a live Opus stream needs: one logical stream at a time, chained
//! streams for new metadata.

/// Header flag: first page of a logical stream.
pub const BOS: u8 = 0x02;
/// Header flag: last page of a logical stream.
pub const EOS: u8 = 0x04;

const fn crc_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut r = (i as u32) << 24;
        let mut k = 0;
        while k < 8 {
            r = if r & 0x8000_0000 != 0 {
                (r << 1) ^ 0x04c1_1db7
            } else {
                r << 1
            };
            k += 1;
        }
        t[i] = r;
        i += 1;
    }
    t
}

const CRC: [u32; 256] = crc_table();

/// The Ogg page checksum.
pub fn crc32(data: &[u8]) -> u32 {
    data.iter()
        .fold(0u32, |c, &b| (c << 8) ^ CRC[((c >> 24) as u8 ^ b) as usize])
}

/// Writes pages of one logical stream.
#[derive(Debug)]
pub struct PageWriter {
    serial: u32,
    seq: u32,
}

impl PageWriter {
    /// A new logical stream.
    pub fn new(serial: u32) -> Self {
        Self { serial, seq: 0 }
    }

    /// One page holding `packets` (each complete), appended to `out`.
    /// `granule` is the position after the last of them. The caller keeps
    /// pages below 255 lacing values.
    pub fn page(&mut self, out: &mut Vec<u8>, packets: &[&[u8]], granule: u64, flags: u8) {
        let mut lacing = Vec::new();
        for p in packets {
            let mut n = p.len();
            while n >= 255 {
                lacing.push(255u8);
                n -= 255;
            }
            lacing.push(n as u8);
        }
        debug_assert!(lacing.len() <= 255, "page too large");
        let start = out.len();
        out.extend_from_slice(b"OggS");
        out.push(0);
        out.push(flags);
        out.extend_from_slice(&granule.to_le_bytes());
        out.extend_from_slice(&self.serial.to_le_bytes());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&[0; 4]); // checksum, filled below
        out.push(lacing.len() as u8);
        out.extend_from_slice(&lacing);
        for p in packets {
            out.extend_from_slice(p);
        }
        let crc = crc32(&out[start..]);
        out[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());
        self.seq += 1;
    }
}

/// The identification header packet.
pub fn opus_head(channels: u8, pre_skip: u16, input_rate: u32) -> Vec<u8> {
    let mut v = b"OpusHead".to_vec();
    v.push(1);
    v.push(channels);
    v.extend_from_slice(&pre_skip.to_le_bytes());
    v.extend_from_slice(&input_rate.to_le_bytes());
    v.extend_from_slice(&0i16.to_le_bytes());
    v.push(0); // channel mapping family 0
    v
}

/// The comment header packet.
pub fn opus_tags(vendor: &str, comments: &[(&str, &str)]) -> Vec<u8> {
    let mut v = b"OpusTags".to_vec();
    let mut put = |s: &str| {
        v.extend_from_slice(&(s.len() as u32).to_le_bytes());
        v.extend_from_slice(s.as_bytes());
    };
    put(vendor);
    let n = comments.len() as u32;
    v.extend_from_slice(&n.to_le_bytes());
    for (k, val) in comments {
        let c = format!("{k}={val}");
        v.extend_from_slice(&(c.len() as u32).to_le_bytes());
        v.extend_from_slice(c.as_bytes());
    }
    v
}

/// A parsed page (for tests and the replay of our own streams).
#[cfg(test)]
pub struct Page {
    pub flags: u8,
    pub granule: u64,
    pub serial: u32,
    pub seq: u32,
    pub packets: Vec<Vec<u8>>,
}

/// Parse a whole stream of pages, checking every checksum.
#[cfg(test)]
pub fn parse(mut data: &[u8]) -> Vec<Page> {
    let mut out = Vec::new();
    while !data.is_empty() {
        assert_eq!(&data[..4], b"OggS", "page sync");
        let n = data[26] as usize;
        let lacing = &data[27..27 + n];
        let body: usize = lacing.iter().map(|&l| l as usize).sum();
        let total = 27 + n + body;
        let mut copy = data[..total].to_vec();
        copy[22..26].fill(0);
        assert_eq!(
            crc32(&copy),
            u32::from_le_bytes(data[22..26].try_into().unwrap()),
            "page checksum"
        );
        let mut packets = Vec::new();
        let mut p = Vec::new();
        let mut at = 27 + n;
        for &l in lacing {
            p.extend_from_slice(&data[at..at + l as usize]);
            at += l as usize;
            if l < 255 {
                packets.push(std::mem::take(&mut p));
            }
        }
        out.push(Page {
            flags: data[5],
            granule: u64::from_le_bytes(data[6..14].try_into().unwrap()),
            serial: u32::from_le_bytes(data[14..18].try_into().unwrap()),
            seq: u32::from_le_bytes(data[18..22].try_into().unwrap()),
            packets,
        });
        data = &data[total..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_carry_packets_of_any_size_with_a_valid_checksum() {
        let mut w = PageWriter::new(7);
        let mut out = Vec::new();
        let big = vec![3u8; 600];
        let exact = vec![4u8; 255];
        w.page(&mut out, &[b"ab", &big, &exact], 960, BOS);
        w.page(&mut out, &[b"x"], 1920, EOS);
        let p = parse(&out);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].packets, vec![b"ab".to_vec(), big, exact]);
        assert_eq!((p[0].serial, p[0].seq, p[0].flags), (7, 0, BOS));
        assert_eq!((p[1].seq, p[1].granule, p[1].flags), (1, 1920, EOS));
    }

    #[test]
    fn opus_headers() {
        let h = opus_head(2, 312, 48_000);
        assert_eq!(h.len(), 19);
        assert_eq!(&h[..8], b"OpusHead");
        let t = opus_tags("v", &[("TITLE", "Äh – x")]);
        assert_eq!(&t[..8], b"OpusTags");
        assert!(t.windows(6).any(|w| w == b"TITLE="));
    }
}
