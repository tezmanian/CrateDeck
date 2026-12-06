//! RTP packets of RAOP: audio, sync, timing, resend; the NTP-style clock.

use std::time::{Duration, Instant};

/// Samples per second of the stream.
pub const RATE: u32 = 44_100;

/// Seconds between 1900 (NTP) and 1970.
const NTP_UNIX: u64 = 2_208_988_800;

/// NTP time as 32.32 fixed point from unix seconds.
pub fn ntp_from_unix(secs: f64) -> u64 {
    let s = secs + NTP_UNIX as f64;
    ((s.trunc() as u64) << 32) | ((s.fract() * 4_294_967_296.0) as u64 & 0xFFFF_FFFF)
}

/// The time base all devices share: one start instant, the same RTP and
/// NTP origin.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    /// Start of the stream.
    pub start: Instant,
    /// Unix time at the start (seconds).
    pub unix_start: f64,
    /// RTP timestamp of the first packet.
    pub ts0: u32,
}

impl Clock {
    /// Starting now.
    pub fn now(ts0: u32) -> Self {
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        Self {
            start: Instant::now(),
            unix_start: unix,
            ts0,
        }
    }

    /// NTP time at `t`.
    pub fn ntp_at(&self, t: Instant) -> u64 {
        ntp_from_unix(self.unix_start + t.saturating_duration_since(self.start).as_secs_f64())
    }

    /// The RTP timestamp that is being sent at `t` (real-time pace).
    pub fn rtp_at(&self, t: Instant) -> u32 {
        let el = t.saturating_duration_since(self.start).as_secs_f64();
        self.ts0.wrapping_add((el * RATE as f64) as u32)
    }

    /// When the packet with `k` frames sent so far is due.
    pub fn due(&self, frames: u64) -> Instant {
        self.start + Duration::from_secs_f64(frames as f64 / RATE as f64)
    }
}

/// An audio packet before it is made device-ready.
#[derive(Debug, Clone, PartialEq)]
pub struct Packet {
    /// Sequence number.
    pub seq: u16,
    /// RTP timestamp (frames).
    pub ts: u32,
    /// First packet of the stream (marker bit).
    pub first: bool,
    /// Payload as ALAC.
    pub alac: Vec<u8>,
    /// Payload as big-endian PCM.
    pub pcm: Vec<u8>,
}

/// Source identifier of our stream.
pub const SSRC: u32 = 0x4344_4B31;

/// The wire form: 12-byte header and the (already encrypted) payload.
pub fn audio_packet(p: &Packet, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(12 + payload.len());
    v.push(0x80);
    v.push(if p.first { 0xE0 } else { 0x60 });
    v.extend_from_slice(&p.seq.to_be_bytes());
    v.extend_from_slice(&p.ts.to_be_bytes());
    v.extend_from_slice(&SSRC.to_be_bytes());
    v.extend_from_slice(payload);
    v
}

/// The sync packet (control port): what is audible now and what is sent now.
pub fn sync_packet(first: bool, ts_audible: u32, ntp: u64, ts_sent: u32) -> Vec<u8> {
    let mut v = vec![if first { 0x90 } else { 0x80 }, 0xD4, 0x00, 0x04];
    v.extend_from_slice(&ts_audible.to_be_bytes());
    v.extend_from_slice(&ntp.to_be_bytes());
    v.extend_from_slice(&ts_sent.to_be_bytes());
    v
}

/// Parsed sync packet.
pub fn parse_sync(b: &[u8]) -> Option<(u32, u64, u32)> {
    if b.len() < 20 || b[1] & 0x7F != 0x54 {
        return None;
    }
    Some((
        u32::from_be_bytes(b[4..8].try_into().ok()?),
        u64::from_be_bytes(b[8..16].try_into().ok()?),
        u32::from_be_bytes(b[16..20].try_into().ok()?),
    ))
}

/// A timing request from the device (payload type 0x52) → our answer
/// (0x53) with its transmit time copied, our receive and send time.
pub fn timing_reply(request: &[u8], received: u64, sent: u64) -> Option<Vec<u8>> {
    if request.len() < 32 || request[1] & 0x7F != 0x52 {
        return None;
    }
    let mut v = vec![0x80, 0xD3, request[2], request[3], 0, 0, 0, 0];
    v.extend_from_slice(&request[24..32]); // reference time = their send time
    v.extend_from_slice(&received.to_be_bytes());
    v.extend_from_slice(&sent.to_be_bytes());
    Some(v)
}

/// A timing request (test receiver).
pub fn timing_request(ntp: u64) -> Vec<u8> {
    let mut v = vec![0x80, 0xD2, 0x00, 0x07, 0, 0, 0, 0];
    v.extend_from_slice(&[0; 16]);
    v.extend_from_slice(&ntp.to_be_bytes());
    v
}

/// A resend request from the device: first missing sequence number and count.
pub fn parse_resend_request(b: &[u8]) -> Option<(u16, u16)> {
    if b.len() < 8 || b[1] & 0x7F != 0x55 {
        return None;
    }
    Some((
        u16::from_be_bytes([b[4], b[5]]),
        u16::from_be_bytes([b[6], b[7]]),
    ))
}

/// A resend request (test receiver).
pub fn resend_request(seq: u16, count: u16) -> Vec<u8> {
    let mut v = vec![0x80, 0xD5, 0x00, 0x01];
    v.extend_from_slice(&seq.to_be_bytes());
    v.extend_from_slice(&count.to_be_bytes());
    v
}

/// The answer to a resend request: the original packet behind a 4-byte
/// header.
pub fn resend_reply(original: &[u8]) -> Vec<u8> {
    let mut v = vec![0x80, 0xD6, 0x00, 0x01];
    v.extend_from_slice(original);
    v
}

/// What arrived on the control port (test receiver).
pub fn unwrap_resend(b: &[u8]) -> Option<&[u8]> {
    (b.len() > 4 && b[1] & 0x7F == 0x56).then(|| &b[4..])
}

/// Parsed audio packet header: (sequence, timestamp, marker).
pub fn parse_audio_header(b: &[u8]) -> Option<(u16, u32, bool)> {
    if b.len() < 12 || b[1] & 0x7F != 0x60 {
        return None;
    }
    Some((
        u16::from_be_bytes([b[2], b[3]]),
        u32::from_be_bytes(b[4..8].try_into().ok()?),
        b[1] & 0x80 != 0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_and_sync_packets_have_the_documented_layout() {
        let p = Packet {
            seq: 0x1234,
            ts: 0xAABB_CCDD,
            first: true,
            alac: vec![],
            pcm: vec![],
        };
        let w = audio_packet(&p, &[1, 2, 3]);
        assert_eq!(&w[..8], &[0x80, 0xE0, 0x12, 0x34, 0xAA, 0xBB, 0xCC, 0xDD]);
        assert_eq!(w.len(), 15);
        assert_eq!(parse_audio_header(&w), Some((0x1234, 0xAABB_CCDD, true)));
        let w = audio_packet(&Packet { first: false, ..p }, &[]);
        assert_eq!(w[1], 0x60);
        let s = sync_packet(true, 100, 0x0102_0304_0506_0708, 88_300);
        assert_eq!(s[0], 0x90);
        assert_eq!(s.len(), 20);
        assert_eq!(parse_sync(&s), Some((100, 0x0102_0304_0506_0708, 88_300)));
        assert_eq!(sync_packet(false, 0, 0, 0)[0], 0x80);
    }

    #[test]
    fn timing_and_resend_messages() {
        let req = timing_request(0x1111_2222_3333_4444);
        let r = timing_reply(&req, 5, 6).unwrap();
        assert_eq!(r[1], 0xD3);
        assert_eq!(&r[8..16], &0x1111_2222_3333_4444u64.to_be_bytes());
        assert_eq!(&r[16..24], &5u64.to_be_bytes());
        assert_eq!(&r[24..32], &6u64.to_be_bytes());
        assert!(timing_reply(&[0; 32], 0, 0).is_none());
        assert_eq!(
            parse_resend_request(&resend_request(65_535, 3)),
            Some((65_535, 3))
        );
        let orig = audio_packet(
            &Packet {
                seq: 9,
                ts: 1,
                first: false,
                alac: vec![],
                pcm: vec![],
            },
            &[7],
        );
        assert_eq!(unwrap_resend(&resend_reply(&orig)), Some(&orig[..]));
    }

    #[test]
    fn the_clock_runs_at_44100_and_counts_ntp() {
        let c = Clock::now(1000);
        let t = c.start + Duration::from_secs(2);
        assert_eq!(c.rtp_at(t), 1000 + 88_200);
        assert_eq!(c.due(44_100), c.start + Duration::from_secs(1));
        // NTP seconds are 70 years of seconds ahead of unix time.
        assert_eq!(ntp_from_unix(0.5) >> 32, NTP_UNIX);
        assert_eq!(ntp_from_unix(0.5) & 0xFFFF_FFFF, 1 << 31);
        assert!(c.ntp_at(t) > c.ntp_at(c.start));
        // The timestamp wraps.
        let w = Clock {
            ts0: u32::MAX - 10,
            ..c
        };
        assert_eq!(
            w.rtp_at(w.start + Duration::from_secs(1)),
            (u32::MAX - 10).wrapping_add(44_100)
        );
    }
}
