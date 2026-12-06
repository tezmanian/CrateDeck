//! The SDP of the `ANNOUNCE`, the volume and the track metadata (DMAP).

use crate::crypto::b64_encode;
use crate::txt::Codec;

/// What the `ANNOUNCE` tells the speaker.
#[derive(Debug, Clone, PartialEq)]
pub struct Announce<'a> {
    /// Session number in the `o=` line.
    pub session: u64,
    /// Our address.
    pub local_ip: &'a str,
    /// The speaker's address.
    pub device_ip: &'a str,
    /// Codec.
    pub codec: Codec,
    /// RSA-encrypted AES key and IV, if the audio is encrypted.
    pub encryption: Option<(&'a [u8], &'a [u8])>,
}

/// The SDP text.
pub fn announce_sdp(a: &Announce) -> String {
    let mut s = format!(
        "v=0\r\no=iTunes {} 0 IN IP4 {}\r\ns=iTunes\r\nc=IN IP4 {}\r\nt=0 0\r\nm=audio 0 RTP/AVP 96\r\n",
        a.session, a.local_ip, a.device_ip
    );
    match a.codec {
        Codec::Alac => s.push_str(
            "a=rtpmap:96 AppleLossless\r\na=fmtp:96 352 0 16 40 10 14 2 255 0 0 44100\r\n",
        ),
        Codec::Pcm => s.push_str("a=rtpmap:96 L16/44100/2\r\n"),
    }
    if let Some((key, iv)) = a.encryption {
        s.push_str(&format!(
            "a=rsaaeskey:{}\r\na=aesiv:{}\r\n",
            b64_encode(key, false),
            b64_encode(iv, false)
        ));
    }
    s
}

/// What an SDP says (test receiver).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedSdp {
    /// `AppleLossless` or `L16`.
    pub codec: String,
    /// Encrypted AES key.
    pub rsa_key: Option<Vec<u8>>,
    /// IV.
    pub iv: Option<Vec<u8>>,
}

/// Parse the parts we write.
pub fn parse_sdp(text: &str) -> ParsedSdp {
    let mut p = ParsedSdp::default();
    for l in text.lines() {
        if let Some(r) = l.strip_prefix("a=rtpmap:96 ") {
            p.codec = r.split('/').next().unwrap_or("").to_string();
        } else if let Some(k) = l.strip_prefix("a=rsaaeskey:") {
            p.rsa_key = crate::crypto::b64_decode(k.trim());
        } else if let Some(v) = l.strip_prefix("a=aesiv:") {
            p.iv = crate::crypto::b64_decode(v.trim());
        }
    }
    p
}

/// Volume in dB for the `SET_PARAMETER`: 0.0 is full, −144 is mute; the
/// usable range is −30…0 dB.
pub fn volume_db(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0 {
        -144.0
    } else {
        -30.0 + 30.0 * v
    }
}

/// The `SET_PARAMETER` body for a volume.
pub fn volume_body(v: f32) -> String {
    format!("volume: {:.6}\r\n", volume_db(v))
}

/// Parse a volume body back (test receiver).
pub fn parse_volume(body: &str) -> Option<f32> {
    body.trim().strip_prefix("volume:")?.trim().parse().ok()
}

fn tag(out: &mut Vec<u8>, code: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(code);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
}

/// Track metadata as a DMAP item (`mlit` with `minm` title, `asar` artist,
/// `asal` album).
pub fn dmap_track(title: &str, artist: &str, album: &str) -> Vec<u8> {
    let mut inner = Vec::new();
    tag(&mut inner, b"minm", title.as_bytes());
    tag(&mut inner, b"asar", artist.as_bytes());
    tag(&mut inner, b"asal", album.as_bytes());
    let mut out = Vec::new();
    tag(&mut out, b"mlit", &inner);
    out
}

/// Read `(title, artist, album)` back from [`dmap_track`].
pub fn parse_dmap_track(b: &[u8]) -> Option<(String, String, String)> {
    if b.len() < 8 || &b[..4] != b"mlit" {
        return None;
    }
    let len = u32::from_be_bytes(b[4..8].try_into().ok()?) as usize;
    let mut body = b.get(8..8 + len)?;
    let (mut t, mut a, mut al) = (String::new(), String::new(), String::new());
    while body.len() >= 8 {
        let n = u32::from_be_bytes(body[4..8].try_into().ok()?) as usize;
        let data = String::from_utf8_lossy(body.get(8..8 + n)?).into_owned();
        match &body[..4] {
            b"minm" => t = data,
            b"asar" => a = data,
            b"asal" => al = data,
            _ => {}
        }
        body = &body[8 + n..];
    }
    Some((t, a, al))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdp_for_alac_with_and_without_encryption() {
        let key = [1u8; 8];
        let iv = [2u8; 4];
        let a = Announce {
            session: 77,
            local_ip: "10.0.0.2",
            device_ip: "10.0.0.9",
            codec: Codec::Alac,
            encryption: Some((&key, &iv)),
        };
        let s = announce_sdp(&a);
        assert!(s.starts_with("v=0\r\no=iTunes 77 0 IN IP4 10.0.0.2\r\n"));
        assert!(s.contains("c=IN IP4 10.0.0.9\r\n"));
        assert!(s.contains(
            "a=rtpmap:96 AppleLossless\r\na=fmtp:96 352 0 16 40 10 14 2 255 0 0 44100\r\n"
        ));
        let p = parse_sdp(&s);
        assert_eq!(p.codec, "AppleLossless");
        assert_eq!(p.rsa_key.as_deref(), Some(&key[..]));
        assert_eq!(p.iv.as_deref(), Some(&iv[..]));
        assert!(!s.contains("=\r\n"), "no base64 padding in the SDP");
    }

    #[test]
    fn pcm_without_encryption_and_volume() {
        let s = announce_sdp(&Announce {
            session: 1,
            local_ip: "a",
            device_ip: "b",
            codec: Codec::Pcm,
            encryption: None,
        });
        assert!(s.contains("a=rtpmap:96 L16/44100/2\r\n") && !s.contains("rsaaeskey"));
        assert_eq!(volume_db(1.0), 0.0);
        assert_eq!(volume_db(0.0), -144.0);
        assert!((volume_db(0.5) + 15.0).abs() < 1e-6);
        assert_eq!(parse_volume(&volume_body(0.5)), Some(-15.0));
    }

    #[test]
    fn dmap_metadata_round_trip() {
        let d = dmap_track("Sunrise", "Ärtist", "Album");
        assert_eq!(&d[..4], b"mlit");
        assert_eq!(
            parse_dmap_track(&d),
            Some(("Sunrise".into(), "Ärtist".into(), "Album".into()))
        );
        assert!(parse_dmap_track(b"xxxx").is_none());
    }
}
