//! A minimal blocking HTTP/1.1 client (one request per connection, with
//! time limits) – enough for device descriptions and SOAP calls to a
//! speaker in the local network. No TLS, no redirects.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// An answer.
#[derive(Debug, Clone)]
pub struct Response {
    /// Status code.
    pub status: u16,
    /// Headers (names lower-case).
    pub headers: Vec<(String, String)>,
    /// Body.
    pub body: Vec<u8>,
}

impl Response {
    /// Header value.
    pub fn header(&self, name: &str) -> Option<&str> {
        let n = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == n)
            .map(|(_, v)| v.as_str())
    }

    /// The body as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }
}

/// A `http://host:port/path` split up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    /// Host (name or address).
    pub host: String,
    /// Port (80 when missing).
    pub port: u16,
    /// Path with query.
    pub path: String,
}

/// Split an `http://` URL.
pub fn parse_url(url: &str) -> Option<Url> {
    let rest = url.strip_prefix("http://")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (hostport, 80),
    };
    (!host.is_empty()).then(|| Url {
        host: host.to_string(),
        port,
        path: path.to_string(),
    })
}

fn read_all(s: &mut TcpStream, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        match s.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.len() > limit {
                    return Err(std::io::Error::other("answer too long"));
                }
            }
            // A speaker that sent everything but does not close.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) && !buf.is_empty() =>
            {
                break
            }
            Err(e) => return Err(e),
        }
    }
    Ok(buf)
}

/// Undo `Transfer-Encoding: chunked`.
fn dechunk(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < body.len() {
        let Some(eol) = body[i..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size = std::str::from_utf8(&body[i..i + eol])
            .ok()
            .and_then(|s| usize::from_str_radix(s.split(';').next().unwrap_or("").trim(), 16).ok())
            .unwrap_or(0);
        i += eol + 2;
        if size == 0 || i + size > body.len() {
            if size > 0 {
                out.extend_from_slice(&body[i..]);
            }
            break;
        }
        out.extend_from_slice(&body[i..i + size]);
        i += size + 2;
    }
    out
}

/// Parse the raw bytes of an answer.
pub fn parse_response(raw: &[u8]) -> Option<Response> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split]).ok()?;
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let mut body = raw[split + 4..].to_vec();
    let get = |n: &str| {
        headers
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.as_str())
    };
    if get("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
        body = dechunk(&body);
    } else if let Some(len) = get("content-length").and_then(|v| v.parse::<usize>().ok()) {
        body.truncate(len);
    }
    Some(Response {
        status,
        headers,
        body,
    })
}

/// Send one request.
pub fn request(
    addr: SocketAddr,
    method: &str,
    host_header: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
) -> std::io::Result<Response> {
    let mut s = TcpStream::connect_timeout(&addr, timeout)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    let mut req =
        format!("{method} {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if !body.is_empty() || method == "POST" {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes())?;
    s.write_all(body)?;
    let raw = read_all(&mut s, 4 << 20)?;
    parse_response(&raw).ok_or_else(|| std::io::Error::other("no valid HTTP answer"))
}

/// `GET url`.
pub fn get(url: &str, timeout: Duration) -> std::io::Result<Response> {
    let u = parse_url(url).ok_or_else(|| std::io::Error::other("not an http:// URL"))?;
    let addr = (u.host.as_str(), u.port)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| std::io::Error::other("host not found"))?;
    request(
        addr,
        "GET",
        &format!("{}:{}", u.host, u.port),
        &u.path,
        &[],
        &[],
        timeout,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_split() {
        assert_eq!(
            parse_url("http://192.168.1.5:1400/xml/device_description.xml"),
            Some(Url {
                host: "192.168.1.5".into(),
                port: 1400,
                path: "/xml/device_description.xml".into()
            })
        );
        assert_eq!(parse_url("http://host").unwrap().port, 80);
        assert!(parse_url("https://x/").is_none());
    }

    #[test]
    fn answers_with_length_and_chunks_are_read() {
        let r = parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nX-A: b\r\n\r\nabcEXTRA")
            .unwrap();
        assert_eq!(
            (r.status, r.text().as_str(), r.header("x-a")),
            (200, "abc", Some("b"))
        );
        let c = parse_response(
            b"HTTP/1.1 500 Err\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n",
        )
        .unwrap();
        assert_eq!((c.status, c.text().as_str()), (500, "abcde"));
        assert!(parse_response(b"garbage").is_none());
    }
}
