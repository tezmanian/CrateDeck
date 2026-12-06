//! RTSP messages as RAOP uses them: building requests, reading responses
//! and requests, Digest authentication, the `Transport` header.

use std::io::{self, Read};

use md5::{Digest, Md5};

/// A request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    /// Method (`OPTIONS`, `ANNOUNCE`, …).
    pub method: String,
    /// URI.
    pub uri: String,
    /// Headers in order (without `CSeq` and `Content-Length`).
    pub headers: Vec<(String, String)>,
    /// Body.
    pub body: Vec<u8>,
}

impl Request {
    /// A request without body.
    pub fn new(method: &str, uri: &str) -> Self {
        Self {
            method: method.into(),
            uri: uri.into(),
            ..Default::default()
        }
    }

    /// Add a header.
    pub fn header(mut self, k: &str, v: impl Into<String>) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }

    /// Set the body and its content type.
    pub fn body(mut self, content_type: &str, body: Vec<u8>) -> Self {
        self.headers
            .push(("Content-Type".into(), content_type.into()));
        self.body = body;
        self
    }

    /// The bytes to send.
    pub fn encode(&self, cseq: u32) -> Vec<u8> {
        let mut s = format!("{} {} RTSP/1.0\r\nCSeq: {cseq}\r\n", self.method, self.uri);
        for (k, v) in &self.headers {
            s.push_str(&format!("{k}: {v}\r\n"));
        }
        if !self.body.is_empty() {
            s.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        }
        s.push_str("\r\n");
        let mut out = s.into_bytes();
        out.extend_from_slice(&self.body);
        out
    }
}

/// A response.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Response {
    /// Status code.
    pub status: u16,
    /// Reason phrase.
    pub reason: String,
    /// Headers.
    pub headers: Vec<(String, String)>,
    /// Body.
    pub body: Vec<u8>,
}

impl Response {
    /// A header (name case does not matter).
    pub fn header(&self, name: &str) -> Option<&str> {
        header_of(&self.headers, name)
    }

    /// Encode (for the test receiver).
    pub fn encode(&self, cseq: u32) -> Vec<u8> {
        let mut s = format!(
            "RTSP/1.0 {} {}\r\nCSeq: {cseq}\r\n",
            self.status, self.reason
        );
        for (k, v) in &self.headers {
            s.push_str(&format!("{k}: {v}\r\n"));
        }
        s.push_str(&format!("Content-Length: {}\r\n\r\n", self.body.len()));
        let mut out = s.into_bytes();
        out.extend_from_slice(&self.body);
        out
    }
}

/// A header value by name.
pub fn header_of<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn read_head(r: &mut impl Read) -> io::Result<String> {
    let mut v = Vec::new();
    let mut b = [0u8; 1];
    while !v.ends_with(b"\r\n\r\n") {
        if v.len() > 16 * 1024 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "head too long"));
        }
        if r.read(&mut b)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "connection closed",
            ));
        }
        v.push(b[0]);
    }
    Ok(String::from_utf8_lossy(&v).into_owned())
}

fn parse_headers(lines: &mut std::str::Lines<'_>) -> Vec<(String, String)> {
    lines
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

fn read_body(r: &mut impl Read, headers: &[(String, String)]) -> io::Result<Vec<u8>> {
    let n: usize = header_of(headers, "Content-Length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; n.min(1 << 20)];
    r.read_exact(&mut body)?;
    Ok(body)
}

/// Read one response.
pub fn read_response(r: &mut impl Read) -> io::Result<Response> {
    let head = read_head(r)?;
    let mut lines = head.lines();
    let status = lines.next().unwrap_or("");
    let mut p = status.splitn(3, ' ');
    let (_, code, reason) = (p.next(), p.next(), p.next());
    let headers = parse_headers(&mut lines);
    let body = read_body(r, &headers)?;
    Ok(Response {
        status: code.and_then(|c| c.parse().ok()).unwrap_or(0),
        reason: reason.unwrap_or("").to_string(),
        headers,
        body,
    })
}

/// Read one request (the test receiver) and its CSeq.
pub fn read_request(r: &mut impl Read) -> io::Result<(Request, u32)> {
    let head = read_head(r)?;
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut p = first.split_whitespace();
    let (method, uri) = (p.next().unwrap_or(""), p.next().unwrap_or(""));
    let headers = parse_headers(&mut lines);
    let body = read_body(r, &headers)?;
    let cseq = header_of(&headers, "CSeq")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let headers = headers
        .into_iter()
        .filter(|(k, _)| {
            !k.eq_ignore_ascii_case("CSeq") && !k.eq_ignore_ascii_case("Content-Length")
        })
        .collect();
    Ok((
        Request {
            method: method.into(),
            uri: uri.into(),
            headers,
            body,
        },
        cseq,
    ))
}

fn md5_hex(s: &str) -> String {
    Md5::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The Digest `response` value (RFC 2617 without qop).
pub fn digest_response(
    user: &str,
    password: &str,
    realm: &str,
    nonce: &str,
    method: &str,
    uri: &str,
) -> String {
    let ha1 = md5_hex(&format!("{user}:{realm}:{password}"));
    let ha2 = md5_hex(&format!("{method}:{uri}"));
    md5_hex(&format!("{ha1}:{nonce}:{ha2}"))
}

/// The value of one `key="value"` in a `WWW-Authenticate` header.
fn auth_param(h: &str, key: &str) -> Option<String> {
    let i = h.find(&format!("{key}=\""))? + key.len() + 2;
    let rest = &h[i..];
    Some(rest[..rest.find('"')?].to_string())
}

/// The `Authorization` header answering a `WWW-Authenticate: Digest …`.
pub fn authorization(
    user: &str,
    password: &str,
    www_authenticate: &str,
    method: &str,
    uri: &str,
) -> Option<String> {
    if !www_authenticate
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("digest")
    {
        return None;
    }
    let realm = auth_param(www_authenticate, "realm")?;
    let nonce = auth_param(www_authenticate, "nonce")?;
    let resp = digest_response(user, password, &realm, &nonce, method, uri);
    Some(format!(
        "Digest username=\"{user}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{uri}\", response=\"{resp}\""
    ))
}

/// Check a client's `Authorization` header (the test receiver).
pub fn check_authorization(
    header: &str,
    password: &str,
    realm: &str,
    nonce: &str,
    method: &str,
) -> bool {
    let (Some(user), Some(uri), Some(resp)) = (
        auth_param(header, "username"),
        auth_param(header, "uri"),
        auth_param(header, "response"),
    ) else {
        return false;
    };
    resp == digest_response(&user, password, realm, nonce, method, &uri)
}

/// Ports from a `Transport` header.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Transport {
    /// Where audio goes.
    pub server_port: u16,
    /// Control port.
    pub control_port: u16,
    /// Timing port.
    pub timing_port: u16,
}

/// Parse `RTP/AVP/UDP;unicast;mode=record;server_port=6000;control_port=6001;timing_port=6002`.
pub fn parse_transport(v: &str) -> Transport {
    let mut t = Transport::default();
    for part in v.split(';') {
        if let Some((k, val)) = part.split_once('=') {
            let n = val.trim().parse().unwrap_or(0);
            match k.trim() {
                "server_port" => t.server_port = n,
                "control_port" => t.control_port = n,
                "timing_port" => t.timing_port = n,
                _ => {}
            }
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_encoding_and_response_parsing() {
        let r = Request::new("ANNOUNCE", "rtsp://10.0.0.2/123")
            .header("User-Agent", "CrateDeck")
            .body("application/sdp", b"v=0\r\n".to_vec());
        let bytes = r.encode(3);
        assert_eq!(
            String::from_utf8_lossy(&bytes),
            "ANNOUNCE rtsp://10.0.0.2/123 RTSP/1.0\r\nCSeq: 3\r\nUser-Agent: CrateDeck\r\nContent-Type: application/sdp\r\nContent-Length: 5\r\n\r\nv=0\r\n"
        );
        let (back, cseq) = read_request(&mut &bytes[..]).unwrap();
        assert_eq!(
            (back.method.as_str(), cseq, back.body.as_slice()),
            ("ANNOUNCE", 3, &b"v=0\r\n"[..])
        );
        assert_eq!(
            header_of(&back.headers, "content-type"),
            Some("application/sdp")
        );
        let resp =
            b"RTSP/1.0 200 OK\r\nCSeq: 3\r\nAudio-Latency: 88200\r\nContent-Length: 2\r\n\r\nhi";
        let r = read_response(&mut &resp[..]).unwrap();
        assert_eq!(
            (r.status, r.reason.as_str(), r.body.as_slice()),
            (200, "OK", &b"hi"[..])
        );
        assert_eq!(r.header("audio-latency"), Some("88200"));
        assert!(read_response(&mut &b"RTSP/1.0 200 OK\r\n"[..]).is_err());
    }

    #[test]
    fn digest_authentication_round_trip() {
        // RFC 2617 style check value computed independently.
        assert_eq!(md5_hex(""), "d41d8cd98f00b204e9800998ecf8427e");
        let www = "Digest realm=\"raop\", nonce=\"abc123\"";
        let h = authorization("iTunes", "secret", www, "ANNOUNCE", "rtsp://h/1").unwrap();
        assert!(h.contains("username=\"iTunes\"") && h.contains("uri=\"rtsp://h/1\""));
        assert!(check_authorization(
            &h, "secret", "raop", "abc123", "ANNOUNCE"
        ));
        assert!(!check_authorization(
            &h, "wrong", "raop", "abc123", "ANNOUNCE"
        ));
        assert!(authorization("u", "p", "Basic realm=\"x\"", "A", "b").is_none());
    }

    #[test]
    fn transport_ports() {
        let t = parse_transport(
            "RTP/AVP/UDP;unicast;mode=record;server_port=6000;control_port=6001;timing_port=6002",
        );
        assert_eq!(
            (t.server_port, t.control_port, t.timing_port),
            (6000, 6001, 6002)
        );
    }
}
