//! Icecast 2 (PUT, and the older SOURCE) and Shoutcast v1: building the
//! requests, reading the server's answers, metadata requests. Pure.

use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

use super::encode::Format;

/// Kind of server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Server {
    /// Icecast 2.
    #[default]
    Icecast,
    /// Shoutcast v1 (also v2 in legacy mode).
    Shoutcast,
}

/// What to tell the server about the stream.
#[derive(Debug, Clone, Default)]
pub struct StreamInfo {
    /// Station name.
    pub name: String,
    /// Description.
    pub description: String,
    /// Genre.
    pub genre: String,
    /// Station web page.
    pub url: String,
    /// List in public directories.
    pub public: bool,
    /// Bitrate (kbit/s).
    pub kbps: u32,
}

/// Why the server did not take the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Wrong user or password.
    Auth,
    /// The mountpoint already has a source.
    MountInUse,
    /// The server does not accept this format.
    Format,
    /// Too many sources.
    TooMany,
    /// Anything else (status line or message).
    Other(String),
}

impl Refusal {
    /// Retrying does not help.
    pub fn is_permanent(&self) -> bool {
        matches!(self, Refusal::Auth | Refusal::Format)
    }
}

/// Base64 (standard alphabet, padded).
pub fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= c.len() {
                s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// A header value without line breaks (no header injection).
fn clean(v: &str) -> String {
    v.chars().filter(|c| !matches!(c, '\r' | '\n')).collect()
}

/// `/mount` with a leading slash and no spaces.
pub fn mount_path(m: &str) -> String {
    let m = clean(m.trim()).replace(' ', "%20");
    format!("/{}", m.trim_start_matches('/'))
}

fn authorization(user: &str, password: &str) -> String {
    format!(
        "Authorization: Basic {}\r\n",
        base64(format!("{}:{}", clean(user), clean(password)).as_bytes())
    )
}

fn ice_headers(info: &StreamInfo) -> String {
    format!(
        "Ice-Name: {}\r\nIce-Description: {}\r\nIce-Genre: {}\r\nIce-URL: {}\r\nIce-Public: {}\r\nIce-Bitrate: {}\r\n",
        clean(&info.name),
        clean(&info.description),
        clean(&info.genre),
        clean(&info.url),
        u8::from(info.public),
        info.kbps
    )
}

const AGENT: &str = concat!("CrateDeck/", env!("CARGO_PKG_VERSION"));

/// Icecast 2.4+: HTTP PUT with `Expect: 100-continue`.
#[allow(clippy::too_many_arguments)]
pub fn icecast_put(
    host: &str,
    port: u16,
    mount: &str,
    user: &str,
    password: &str,
    format: Format,
    info: &StreamInfo,
) -> String {
    format!(
        "PUT {} HTTP/1.1\r\nHost: {}:{port}\r\n{}User-Agent: {AGENT}\r\nContent-Type: {}\r\n{}Expect: 100-continue\r\n\r\n",
        mount_path(mount),
        clean(host),
        authorization(user, password),
        format.content_type(),
        ice_headers(info)
    )
}

/// The older SOURCE request.
pub fn icecast_source(
    mount: &str,
    user: &str,
    password: &str,
    format: Format,
    info: &StreamInfo,
) -> String {
    format!(
        "SOURCE {} ICE/1.0\r\n{}User-Agent: {AGENT}\r\nContent-Type: {}\r\n{}\r\n",
        mount_path(mount),
        authorization(user, password),
        format.content_type(),
        ice_headers(info)
    )
}

/// Shoutcast v1: the first line is the password.
pub fn shoutcast_login(password: &str) -> String {
    format!("{}\r\n", clean(password))
}

/// Shoutcast v1: headers after the server said OK.
pub fn shoutcast_headers(format: Format, info: &StreamInfo) -> String {
    format!(
        "icy-name:{}\r\nicy-genre:{}\r\nicy-url:{}\r\nicy-pub:{}\r\nicy-br:{}\r\ncontent-type:{}\r\n\r\n",
        clean(&info.name),
        clean(&info.genre),
        clean(&info.url),
        u8::from(info.public),
        info.kbps,
        format.content_type()
    )
}

/// The response of Icecast. `Ok(())` = send the stream now.
pub fn icecast_response(text: &str) -> Result<(), Refusal> {
    let status = text.lines().next().unwrap_or("").trim();
    let code: u32 = status
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    if code == 100 || code == 200 {
        return Ok(());
    }
    let low = text.to_ascii_lowercase();
    Err(if code == 401 || low.contains("authentication") {
        Refusal::Auth
    } else if low.contains("mountpoint in use") || low.contains("already in use") {
        Refusal::MountInUse
    } else if low.contains("content-type") || code == 415 {
        Refusal::Format
    } else if low.contains("too many") || low.contains("limit") {
        Refusal::TooMany
    } else if code == 403 {
        Refusal::MountInUse
    } else {
        Refusal::Other(if status.is_empty() {
            "keine Antwort".into()
        } else {
            status.to_string()
        })
    })
}

/// Icecast answered a PUT in a way that suggests a server without PUT.
pub fn try_source_instead(text: &str) -> bool {
    let code = text.split_whitespace().nth(1).unwrap_or("");
    text.trim().is_empty() || matches!(code, "400" | "405" | "501")
}

/// The answer to the Shoutcast password line.
pub fn shoutcast_response(text: &str) -> Result<(), Refusal> {
    let first = text.lines().next().unwrap_or("").trim();
    if first.starts_with("OK") {
        return Ok(());
    }
    let low = text.to_ascii_lowercase();
    Err(if low.contains("password") || low.contains("denied") {
        Refusal::Auth
    } else if low.contains("in use") || low.contains("already") {
        Refusal::MountInUse
    } else {
        Refusal::Other(if first.is_empty() {
            "keine Antwort".into()
        } else {
            first.to_string()
        })
    })
}

fn enc(s: &str) -> String {
    utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()
}

/// Metadata update through the admin interface (MP3 streams).
#[allow(clippy::too_many_arguments)]
pub fn metadata_request(
    server: Server,
    host: &str,
    port: u16,
    mount: &str,
    user: &str,
    password: &str,
    title: &str,
) -> String {
    match server {
        Server::Icecast => format!(
            "GET /admin/metadata?mount={}&mode=updinfo&charset=UTF-8&song={} HTTP/1.1\r\nHost: {}:{port}\r\n{}User-Agent: {AGENT}\r\nConnection: close\r\n\r\n",
            enc(&mount_path(mount)),
            enc(title),
            clean(host),
            authorization(user, password)
        ),
        // Shoutcast wants a browser-like agent.
        Server::Shoutcast => format!(
            "GET /admin.cgi?pass={}&mode=updinfo&song={} HTTP/1.1\r\nHost: {}:{port}\r\nUser-Agent: Mozilla/5.0 (compatible; {AGENT})\r\nConnection: close\r\n\r\n",
            enc(password),
            enc(title),
            clean(host)
        ),
    }
}

/// Fill `{artist}` and `{title}`; empty parts leave no stray dash.
pub fn format_title(pattern: &str, artist: &str, title: &str) -> String {
    let s = pattern
        .replace("{artist}", artist)
        .replace("{title}", title);
    let s = s.trim().trim_matches(|c| c == '–' || c == '-' || c == ' ');
    clean(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> StreamInfo {
        StreamInfo {
            name: "My\r\nInjected: x".into(),
            description: "d".into(),
            genre: "House".into(),
            url: "http://x".into(),
            public: false,
            kbps: 128,
        }
    }

    #[test]
    fn icecast_put_and_source_headers() {
        assert_eq!(base64(b"source:hackme"), "c291cmNlOmhhY2ttZQ==");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"abc"), "YWJj");
        let r = icecast_put("h", 8000, "live", "source", "hackme", Format::Opus, &info());
        assert!(r.starts_with("PUT /live HTTP/1.1\r\nHost: h:8000\r\n"));
        assert!(r.contains("Authorization: Basic c291cmNlOmhhY2ttZQ==\r\n"));
        assert!(r.contains("Content-Type: audio/ogg\r\n"));
        assert!(
            r.contains("Ice-Name: MyInjected: x\r\n"),
            "no header injection"
        );
        assert!(r.contains("Ice-Public: 0\r\n") && r.contains("Ice-Genre: House\r\n"));
        assert!(r.contains("Expect: 100-continue\r\n\r\n"));
        let s = icecast_source("/live", "source", "hackme", Format::Mp3, &info());
        assert!(s.starts_with("SOURCE /live ICE/1.0\r\n"));
        assert!(s.contains("Content-Type: audio/mpeg\r\n") && s.ends_with("\r\n\r\n"));
    }

    #[test]
    fn shoutcast_v1() {
        assert_eq!(shoutcast_login("pw\r\n"), "pw\r\n");
        let h = shoutcast_headers(Format::Mp3, &info());
        assert!(h.contains("icy-name:MyInjected: x\r\n"));
        assert!(h.contains("icy-br:128\r\n") && h.ends_with("content-type:audio/mpeg\r\n\r\n"));
        assert_eq!(shoutcast_response("OK2\r\nicy-caps:11\r\n\r\n"), Ok(()));
        assert_eq!(
            shoutcast_response("invalid password\r\n"),
            Err(Refusal::Auth)
        );
        assert!(matches!(shoutcast_response(""), Err(Refusal::Other(_))));
    }

    #[test]
    fn server_answers_become_clear_reasons() {
        assert_eq!(icecast_response("HTTP/1.1 100 Continue\r\n\r\n"), Ok(()));
        assert_eq!(icecast_response("HTTP/1.0 200 OK\r\n"), Ok(()));
        assert_eq!(
            icecast_response("HTTP/1.1 401 Authentication Required\r\n"),
            Err(Refusal::Auth)
        );
        assert_eq!(
            icecast_response("HTTP/1.1 403 Forbidden\r\n\r\nMountpoint in use"),
            Err(Refusal::MountInUse)
        );
        assert_eq!(
            icecast_response("HTTP/1.1 403 Forbidden\r\n\r\nContent-type not supported"),
            Err(Refusal::Format)
        );
        assert_eq!(
            icecast_response("HTTP/1.1 403 Forbidden\r\n\r\ntoo many sources connected"),
            Err(Refusal::TooMany)
        );
        assert!(Refusal::Auth.is_permanent());
        assert!(!Refusal::MountInUse.is_permanent());
        assert!(try_source_instead("HTTP/1.1 405 Method Not Allowed"));
        assert!(try_source_instead(""));
        assert!(!try_source_instead("HTTP/1.1 401 Nope"));
    }

    #[test]
    fn metadata_and_titles() {
        let r = metadata_request(Server::Icecast, "h", 8000, "live", "source", "pw", "A & B");
        assert!(r.starts_with("GET /admin/metadata?mount=%2Flive&mode=updinfo"));
        assert!(r.contains("song=A%20%26%20B "));
        let r = metadata_request(Server::Shoutcast, "h", 8000, "", "", "p w", "x");
        assert!(r.starts_with("GET /admin.cgi?pass=p%20w&mode=updinfo&song=x "));
        assert!(r.contains("Mozilla"));
        assert_eq!(
            format_title("{artist} – {title}", "Ann", "Song"),
            "Ann – Song"
        );
        assert_eq!(format_title("{artist} – {title}", "", "Song"), "Song");
        assert_eq!(format_title("{artist} – {title}", "Ann", ""), "Ann");
    }
}
