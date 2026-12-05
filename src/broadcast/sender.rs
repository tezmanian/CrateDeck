//! The sender thread: connects, takes the master from the tap, encodes and
//! sends; reconnects with growing pauses. Everything else keeps running
//! while the connection is down. Never touches the audio callback.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use core_audio::tap::TapHandle;

use super::encode::{self, Convert, Format};
use super::protocol::{self, Refusal, Server, StreamInfo};

/// Pause before attempt `n` (0-based) after a lost connection.
pub fn retry_delay(n: u32) -> Duration {
    const S: [u64; 5] = [1, 2, 5, 10, 30];
    Duration::from_secs(S[(n as usize).min(S.len() - 1)])
}

/// Where and what to send.
#[derive(Debug, Clone)]
pub struct Target {
    /// Server kind.
    pub server: Server,
    /// Host name or address.
    pub host: String,
    /// Port (Shoutcast: the listener port; sources go to port + 1).
    pub port: u16,
    /// Icecast mountpoint.
    pub mount: String,
    /// User (Icecast: usually `source`).
    pub user: String,
    /// Password.
    pub password: String,
    /// TLS (Icecast over HTTPS).
    pub tls: bool,
    /// Format.
    pub format: Format,
    /// kbit/s.
    pub kbps: u32,
    /// Sample rate of the stream.
    pub rate: u32,
    /// Station information.
    pub info: StreamInfo,
}

/// Why the stream is not running.
#[derive(Debug, Clone, PartialEq)]
pub enum Reason {
    /// The server refused.
    Refused(Refusal),
    /// Network trouble (text of the error).
    Network(String),
}

/// What the sender does right now.
#[derive(Debug, Clone, Default)]
pub enum State {
    /// Not started or stopped.
    #[default]
    Stopped,
    /// Connecting.
    Connecting,
    /// Sending since.
    OnAir(Instant),
    /// Waiting to try again.
    Retrying {
        /// Next attempt.
        at: Instant,
        /// Why it was lost.
        reason: Reason,
    },
    /// Gave up (retrying does not help).
    Failed(Reason),
}

/// Status for the GUI and MCP.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// State.
    pub state: State,
    /// Frames dropped because the network was too slow.
    pub dropped_frames: u64,
    /// Bytes sent.
    pub bytes: u64,
    /// Number of lost connections.
    pub losses: u32,
}

struct Shared {
    status: Mutex<Status>,
    stop: AtomicBool,
    titles: Mutex<VecDeque<(u64, String)>>,
    serial: AtomicU64,
}

impl Shared {
    fn set(&self, s: State) {
        if let Ok(mut st) = self.status.lock() {
            st.state = s;
        }
    }

    /// Sleep unless stopped. False when stopped.
    fn wait(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.stop.load(Ordering::Relaxed) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        !self.stop.load(Ordering::Relaxed)
    }
}

/// A running broadcast.
pub struct Broadcast {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    /// Format being sent.
    pub format: Format,
    /// kbit/s.
    pub kbps: u32,
}

/// Seconds of audio that may wait for a slow network.
const QUEUE_SECS: usize = 6;

trait Conn: Read + Write + Send {
    /// The server closed (plain sockets only).
    fn closed(&mut self) -> bool;
}

impl Conn for TcpStream {
    fn closed(&mut self) -> bool {
        if self.set_nonblocking(true).is_err() {
            return true;
        }
        let mut b = [0u8; 64];
        let r = self.peek(&mut b);
        let _ = self.set_nonblocking(false);
        matches!(r, Ok(0)) || matches!(&r, Err(e) if e.kind() != std::io::ErrorKind::WouldBlock)
    }
}

type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

impl Conn for Tls {
    fn closed(&mut self) -> bool {
        false // noticed by the next write
    }
}

fn tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("{host}: {e}"))?
        .next()
        .ok_or_else(|| format!("{host}: keine Adresse"))?;
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(8)).map_err(|e| e.to_string())?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    Ok(s)
}

// `ring` instead of the default aws-lc-rs: aws-lc needs CMake and NASM to
// build, ring only a C compiler. rustls marks it deprecated because it lacks
// post-quantum key exchange, which an audio stream login does not need.
#[allow(deprecated)]
fn tls(host: &str, sock: TcpStream) -> Result<Tls, String> {
    let mut roots = rustls::RootCertStore::empty();
    for c in rustls_native_certs::load_native_certs().certs {
        let _ = roots.add(c);
    }
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let name =
        rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
    let conn = rustls::ClientConnection::new(Arc::new(cfg), name).map_err(|e| e.to_string())?;
    Ok(rustls::StreamOwned::new(conn, sock))
}

fn open(t: &Target, port: u16) -> Result<Box<dyn Conn>, Reason> {
    let net = Reason::Network;
    let s = tcp(&t.host, port).map_err(net)?;
    Ok(if t.tls && t.server == Server::Icecast {
        Box::new(tls(&t.host, s).map_err(Reason::Network)?)
    } else {
        Box::new(s)
    })
}

/// Read the answer: until the blank line, the end, or the timeout.
fn read_reply(c: &mut dyn Conn) -> String {
    let mut v = Vec::new();
    let mut buf = [0u8; 512];
    let end = Instant::now() + Duration::from_secs(6);
    while Instant::now() < end && v.len() < 4096 {
        match c.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => v.extend_from_slice(&buf[..n]),
        }
        let s = String::from_utf8_lossy(&v);
        if s.contains("\r\n\r\n") {
            // An error may carry its reason in the body.
            if !s.contains(" 100 ") && !s.contains(" 200 ") && !s.starts_with("OK") {
                if let Ok(n) = c.read(&mut buf) {
                    v.extend_from_slice(&buf[..n]);
                }
            }
            break;
        }
        if s.starts_with("invalid") {
            break;
        }
    }
    String::from_utf8_lossy(&v).into_owned()
}

fn send_text(c: &mut dyn Conn, text: &str) -> Result<(), Reason> {
    c.write_all(text.as_bytes())
        .and_then(|_| c.flush())
        .map_err(|e| Reason::Network(e.to_string()))
}

/// Connect and log in; afterwards the stream can be written.
fn connect(t: &Target) -> Result<Box<dyn Conn>, Reason> {
    match t.server {
        Server::Icecast => {
            let mut c = open(t, t.port)?;
            let req = protocol::icecast_put(
                &t.host,
                t.port,
                &t.mount,
                &t.user,
                &t.password,
                t.format,
                &t.info,
            );
            send_text(c.as_mut(), &req)?;
            let reply = read_reply(c.as_mut());
            if protocol::try_source_instead(&reply) {
                let mut c = open(t, t.port)?;
                let req =
                    protocol::icecast_source(&t.mount, &t.user, &t.password, t.format, &t.info);
                send_text(c.as_mut(), &req)?;
                let reply = read_reply(c.as_mut());
                protocol::icecast_response(&reply).map_err(Reason::Refused)?;
                return Ok(c);
            }
            protocol::icecast_response(&reply).map_err(Reason::Refused)?;
            Ok(c)
        }
        Server::Shoutcast => {
            let mut c = open(t, t.port.saturating_add(1))?;
            send_text(c.as_mut(), &protocol::shoutcast_login(&t.password))?;
            let reply = read_reply(c.as_mut());
            protocol::shoutcast_response(&reply).map_err(Reason::Refused)?;
            send_text(c.as_mut(), &protocol::shoutcast_headers(t.format, &t.info))?;
            Ok(c)
        }
    }
}

/// Tell the server the title (MP3: admin interface), off this thread.
fn push_metadata(t: &Target, title: &str) {
    let t = t.clone();
    let title = title.to_string();
    let _ = std::thread::Builder::new()
        .name("cratedeck-metadata".into())
        .spawn(move || {
            let req = protocol::metadata_request(
                t.server,
                &t.host,
                t.port,
                &t.mount,
                &t.user,
                &t.password,
                &title,
            );
            let sent = open(&t, t.port).and_then(|mut c| {
                send_text(c.as_mut(), &req)?;
                let reply = read_reply(c.as_mut());
                if reply.contains(" 200 ") {
                    Ok(())
                } else {
                    Err(Reason::Network(
                        reply.lines().next().unwrap_or("keine Antwort").to_string(),
                    ))
                }
            });
            if let Err(e) = sent {
                tracing::warn!("Titel nicht übertragen: {e:?}");
            }
        });
}

/// Send on an open connection until stopped or it breaks.
fn stream(
    t: &Target,
    conn: &mut dyn Conn,
    tap: &TapHandle,
    shared: &Shared,
    title: &mut String,
) -> Result<(), Reason> {
    let serial = shared.serial.fetch_add(1, Ordering::Relaxed) as u32;
    let mut enc =
        encode::create(t.format, t.kbps, t.rate, serial, &t.info.name).map_err(Reason::Network)?;
    let sub = tap.subscribe(t.rate as usize * QUEUE_SECS);
    let dropped_before = shared.status.lock().map(|s| s.dropped_frames).unwrap_or(0);
    let mut convert: Option<(u32, Convert)> = None;
    let mut out = Vec::new();
    let mut pcm = Vec::new();
    // The title known at connect time.
    if !title.is_empty() {
        enc.set_title(title, &mut out).map_err(Reason::Network)?;
        if t.format == Format::Mp3 {
            push_metadata(t, title);
        }
    }
    let io = |e: std::io::Error| Reason::Network(e.to_string());
    loop {
        if shared.stop.load(Ordering::Relaxed) {
            out.clear();
            if enc.finish(&mut out).is_ok() {
                let _ = conn.write_all(&out);
                let _ = conn.flush();
            }
            return Ok(());
        }
        let Some(block) = sub.recv(Duration::from_millis(100)) else {
            if conn.closed() {
                return Err(Reason::Network("Server hat getrennt".into()));
            }
            continue;
        };
        if convert.as_ref().map(|c| c.0) != Some(block.rate) {
            convert = Some((
                block.rate,
                Convert::new(block.rate, t.rate).map_err(Reason::Network)?,
            ));
        }
        out.clear();
        // Title changes take effect at their place in the audio.
        if let Ok(mut q) = shared.titles.lock() {
            while q
                .front()
                .is_some_and(|(f, _)| *f < block.start + block.frames() as u64)
            {
                if let Some((_, new)) = q.pop_front() {
                    if new != *title {
                        *title = new;
                        enc.set_title(title, &mut out).map_err(Reason::Network)?;
                        if t.format == Format::Mp3 {
                            push_metadata(t, title);
                        }
                    }
                }
            }
        }
        pcm.clear();
        if let Some((_, c)) = convert.as_mut() {
            c.push(&block.samples, &mut pcm).map_err(Reason::Network)?;
        }
        enc.encode(&pcm, &mut out).map_err(Reason::Network)?;
        if !out.is_empty() {
            conn.write_all(&out).map_err(io)?;
            conn.flush().map_err(io)?;
        }
        if conn.closed() {
            return Err(Reason::Network("Server hat getrennt".into()));
        }
        if let Ok(mut s) = shared.status.lock() {
            s.bytes += out.len() as u64;
            s.dropped_frames = dropped_before + sub.dropped_frames();
        }
    }
}

fn run(t: Target, tap: TapHandle, shared: Arc<Shared>) {
    let mut attempt = 0;
    let mut title = String::new();
    while !shared.stop.load(Ordering::Relaxed) {
        shared.set(State::Connecting);
        let reason = match connect(&t) {
            Ok(mut c) => {
                tracing::info!("Auf Sendung: {}:{}", t.host, t.port);
                shared.set(State::OnAir(Instant::now()));
                attempt = 0;
                match stream(&t, c.as_mut(), &tap, &shared, &mut title) {
                    Ok(()) => break,
                    Err(e) => {
                        if let Ok(mut s) = shared.status.lock() {
                            s.losses += 1;
                        }
                        e
                    }
                }
            }
            Err(e) => e,
        };
        if shared.stop.load(Ordering::Relaxed) {
            break;
        }
        if matches!(&reason, Reason::Refused(r) if r.is_permanent()) {
            tracing::error!("Sendung abgelehnt: {reason:?}");
            shared.set(State::Failed(reason));
            return;
        }
        let pause = retry_delay(attempt);
        attempt += 1;
        tracing::warn!("Verbindung getrennt ({reason:?}) – neuer Versuch in {pause:?}");
        shared.set(State::Retrying {
            at: Instant::now() + pause,
            reason,
        });
        // Titles that arrive meanwhile are still current.
        if !shared.wait(pause) {
            break;
        }
        if let Ok(mut q) = shared.titles.lock() {
            if let Some((_, last)) = q.drain(..).next_back() {
                title = last;
            }
        }
    }
    shared.set(State::Stopped);
}

impl Broadcast {
    /// Start sending.
    pub fn start(target: Target, tap: TapHandle) -> Self {
        let shared = Arc::new(Shared {
            status: Mutex::new(Status {
                state: State::Connecting,
                ..Default::default()
            }),
            stop: AtomicBool::new(false),
            titles: Mutex::new(VecDeque::new()),
            serial: AtomicU64::new(std::process::id() as u64),
        });
        let (format, kbps) = (target.format, target.kbps);
        let s2 = shared.clone();
        let thread = std::thread::Builder::new()
            .name("cratedeck-broadcast".into())
            .spawn(move || run(target, tap, s2))
            .ok();
        Self {
            shared,
            thread,
            format,
            kbps,
        }
    }

    /// The title from the tap frame `at` on.
    pub fn set_title(&self, at: u64, title: String) {
        if let Ok(mut q) = self.shared.titles.lock() {
            q.push_back((at, title));
        }
    }

    /// Current status.
    pub fn status(&self) -> Status {
        self.shared
            .status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// Ask to stop (does not wait).
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }

    /// Stop and wait for the last bytes.
    pub fn finish(mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Broadcast {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Only check that the server takes us (then disconnect).
pub fn test_connection(t: &Target) -> Result<(), Reason> {
    connect(t).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_audio::tap::{MasterTap, TAP_RING};
    use std::net::TcpListener;

    #[test]
    fn retry_pauses_grow_and_stay_at_thirty_seconds() {
        let s: Vec<u64> = (0..7).map(|n| retry_delay(n).as_secs()).collect();
        assert_eq!(s, [1, 2, 5, 10, 30, 30, 30]);
    }

    /// Feeds a quiet tone into a tap at about real time until dropped.
    struct Feed {
        stop: Arc<AtomicBool>,
        tap: MasterTap,
        thread: Option<JoinHandle<()>>,
    }

    impl Feed {
        fn new() -> Self {
            let shared = Arc::new(core_audio::Shared::new());
            shared.master.sample_rate.set(48_000);
            let (mut tx, rx) = rtrb::RingBuffer::new(TAP_RING);
            let tap = MasterTap::spawn(shared, rx);
            let stop = Arc::new(AtomicBool::new(false));
            let s2 = stop.clone();
            let thread = std::thread::spawn(move || {
                let mut i = 0u64;
                while !s2.load(Ordering::Relaxed) {
                    for _ in 0..480 {
                        let v = (i as f32 * 0.05).sin() * 0.3;
                        i += 1;
                        let _ = tx.push(v);
                        let _ = tx.push(v);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
            Feed {
                stop,
                tap,
                thread: Some(thread),
            }
        }
    }

    impl Drop for Feed {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// Read a request up to the blank line.
    fn request(s: &mut TcpStream) -> String {
        let mut v = Vec::new();
        let mut b = [0u8; 1];
        while !v.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
            v.push(b[0]);
        }
        String::from_utf8_lossy(&v).into_owned()
    }

    fn target(port: u16, server: Server, format: Format) -> Target {
        Target {
            server,
            host: "127.0.0.1".into(),
            port,
            mount: "/live".into(),
            user: "source".into(),
            password: "pw".into(),
            tls: false,
            format,
            kbps: 128,
            rate: 48_000,
            info: StreamInfo {
                name: "Test".into(),
                kbps: 128,
                ..Default::default()
            },
        }
    }

    /// Read from the stream until `n` bytes or the timeout.
    fn take(s: &mut TcpStream, n: usize) -> Vec<u8> {
        let mut v = Vec::new();
        let mut b = [0u8; 4096];
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        while v.len() < n {
            match s.read(&mut b) {
                Ok(0) | Err(_) => break,
                Ok(k) => v.extend_from_slice(&b[..k]),
            }
        }
        v
    }

    fn wait_for(b: &Broadcast, f: impl Fn(&State) -> bool) -> State {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let s = b.status().state;
            if f(&s) || Instant::now() > end {
                return s;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn sends_ogg_to_icecast_and_reconnects_after_a_break() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            // First connection: take some data, then cut it off.
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                let head = request(&mut s);
                s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
                let data = take(&mut s, 6000);
                seen.push((head, data));
            }
            seen
        });
        let feed = Feed::new();
        let b = Broadcast::start(
            target(port, Server::Icecast, Format::Opus),
            feed.tap.handle(),
        );
        b.set_title(0, "A – B".into());
        let seen = server.join().unwrap();
        for (head, data) in &seen {
            assert!(head.starts_with("PUT /live HTTP/1.1"), "{head}");
            assert!(head.contains("Content-Type: audio/ogg"));
            assert!(data.starts_with(b"OggS"), "an Ogg stream");
        }
        assert!(b.status().losses >= 1, "noticed the cut");
        b.finish();
    }

    #[test]
    fn shoutcast_v1_logs_in_on_the_next_port_and_sends_mp3() {
        // Sources connect to port + 1.
        let (l, port) = loop {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let p = l.local_addr().unwrap().port();
            if p > 1 {
                break (l, p - 1);
            }
        };
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut line = Vec::new();
            let mut b = [0u8; 1];
            while !line.ends_with(b"\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                line.push(b[0]);
            }
            s.write_all(b"OK2\r\nicy-caps:11\r\n\r\n").unwrap();
            let head = request(&mut s);
            let data = take(&mut s, 4000);
            (String::from_utf8_lossy(&line).into_owned(), head, data)
        });
        let feed = Feed::new();
        let b = Broadcast::start(
            target(port, Server::Shoutcast, Format::Mp3),
            feed.tap.handle(),
        );
        let (pw, head, data) = server.join().unwrap();
        assert_eq!(pw, "pw\r\n");
        assert!(head.contains("content-type:audio/mpeg"), "{head}");
        assert!(data.windows(2).any(|w| w[0] == 0xFF && w[1] & 0xE0 == 0xE0));
        b.finish();
    }

    #[test]
    fn a_wrong_password_is_a_clear_permanent_error() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().take(2) {
                let mut s = s.unwrap();
                request(&mut s);
                let _ = s.write_all(b"HTTP/1.1 401 Unauthorized\r\n\r\n");
            }
        });
        let feed = Feed::new();
        let t = target(port, Server::Icecast, Format::Opus);
        assert_eq!(test_connection(&t), Err(Reason::Refused(Refusal::Auth)));
        let b = Broadcast::start(t, feed.tap.handle());
        let s = wait_for(&b, |s| matches!(s, State::Failed(_)));
        assert!(
            matches!(s, State::Failed(Reason::Refused(Refusal::Auth))),
            "{s:?}"
        );
        b.finish();
    }
}
