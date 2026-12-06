//! The stream server: speakers fetch the master from here as an HTTP
//! stream (MP3, with ICY metadata when they ask for it).
//!
//! The audio is encoded once by the caller and pushed into a [`Hub`]; every
//! connected speaker gets the same bytes through its own bounded queue. A
//! speaker that cannot keep up is cut off without disturbing the others.
//! Only the one path `/<token>/stream.mp3` is served – nothing else, no
//! files. The server listens on one interface address, not on all.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};

/// Audio bytes between two ICY metadata blocks.
pub const ICY_METAINT: usize = 16_000;
/// Chunks a client may have waiting before it is cut off.
pub const QUEUE_CHUNKS: usize = 400;
/// Most simultaneous clients.
const MAX_CLIENTS: usize = 32;

/// Distributes encoded audio to all connected clients.
#[derive(Default)]
pub struct Hub {
    clients: Mutex<Vec<Sender<Arc<Vec<u8>>>>>,
    title: Mutex<String>,
    queue: usize,
}

impl Hub {
    /// A new hub (client queues of [`QUEUE_CHUNKS`]).
    pub fn new() -> Arc<Hub> {
        Self::with_queue(QUEUE_CHUNKS)
    }

    /// A hub with a given queue length per client (tests).
    pub fn with_queue(queue: usize) -> Arc<Hub> {
        Arc::new(Hub {
            queue,
            ..Default::default()
        })
    }

    /// Send a chunk to everyone; clients that are full or gone are dropped.
    pub fn push(&self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let chunk = Arc::new(data.to_vec());
        if let Ok(mut c) = self.clients.lock() {
            c.retain(|tx| match tx.try_send(chunk.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
            });
        }
    }

    /// The title the ICY metadata shows.
    pub fn set_title(&self, title: &str) {
        if let Ok(mut t) = self.title.lock() {
            *t = title.to_string();
        }
    }

    /// The current title.
    pub fn title(&self) -> String {
        self.title.lock().map(|t| t.clone()).unwrap_or_default()
    }

    /// Connected clients.
    pub fn clients(&self) -> usize {
        self.clients.lock().map(|c| c.len()).unwrap_or(0)
    }

    fn add_client(&self) -> Receiver<Arc<Vec<u8>>> {
        let (tx, rx) = bounded(self.queue.max(1));
        if let Ok(mut c) = self.clients.lock() {
            c.push(tx);
        }
        rx
    }
}

/// One ICY metadata block for `title` (`StreamTitle='…';`, padded to
/// multiples of 16 bytes, length in units of 16 in the first byte).
pub fn icy_block(title: &str) -> Vec<u8> {
    if title.is_empty() {
        return vec![0];
    }
    // A quote ends the field: replace it.
    let clean: String = title
        .chars()
        .map(|c| if c == '\'' { '’' } else { c })
        .collect();
    let mut text = format!("StreamTitle='{clean}';").into_bytes();
    // At most 255 × 16 bytes.
    text.truncate(255 * 16);
    let units = text.len().div_ceil(16);
    text.resize(units * 16, 0);
    let mut out = Vec::with_capacity(text.len() + 1);
    out.push(units as u8);
    out.extend_from_slice(&text);
    out
}

/// Puts ICY metadata blocks into an audio stream every [`ICY_METAINT`]
/// bytes. A block carries the title only when it changed since the last
/// one (an empty block otherwise).
#[derive(Debug, Default)]
pub struct IcyWriter {
    until_block: usize,
    last_title: Option<String>,
}

impl IcyWriter {
    /// A writer at the start of a stream.
    pub fn new() -> Self {
        Self {
            until_block: ICY_METAINT,
            last_title: None,
        }
    }

    /// Append `audio` to `out`, with metadata blocks where they are due.
    pub fn feed(&mut self, mut audio: &[u8], title: &str, out: &mut Vec<u8>) {
        while !audio.is_empty() {
            let n = audio.len().min(self.until_block);
            out.extend_from_slice(&audio[..n]);
            audio = &audio[n..];
            self.until_block -= n;
            if self.until_block == 0 {
                if self.last_title.as_deref() != Some(title) {
                    out.extend_from_slice(&icy_block(title));
                    self.last_title = Some(title.to_string());
                } else {
                    out.push(0);
                }
                self.until_block = ICY_METAINT;
            }
        }
    }
}

/// The running server.
pub struct StreamServer {
    addr: SocketAddr,
    token: String,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl StreamServer {
    /// Listen on `bind` (port 0 = a free one) and serve the hub's stream.
    pub fn start(bind: Ipv4Addr, port: u16, hub: Arc<Hub>) -> std::io::Result<Self> {
        let listener = TcpListener::bind((bind, port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let token = format!(
            "{:016x}{:016x}",
            rand::random::<u64>(),
            rand::random::<u64>()
        );
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let (st, tk) = (stop.clone(), token.clone());
        let join = std::thread::Builder::new()
            .name("cratedeck-stream-server".into())
            .spawn(move || {
                while !st.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((s, _)) => {
                            if active.load(Ordering::Relaxed) >= MAX_CLIENTS {
                                continue;
                            }
                            active.fetch_add(1, Ordering::Relaxed);
                            let (h, t, a, sp) =
                                (hub.clone(), tk.clone(), active.clone(), st.clone());
                            let _ = std::thread::Builder::new()
                                .name("cratedeck-stream-client".into())
                                .spawn(move || {
                                    serve(s, &h, &t, &sp);
                                    a.fetch_sub(1, Ordering::Relaxed);
                                });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(100)),
                    }
                }
            })?;
        Ok(Self {
            addr,
            token,
            stop,
            join: Some(join),
        })
    }

    /// The address it listens on.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The URL a speaker at `via` fetches (`via` = our address it reaches).
    pub fn url(&self, via: Ipv4Addr) -> String {
        format!(
            "http://{via}:{}/{}/stream.mp3",
            self.addr.port(),
            self.token
        )
    }

    /// Stop serving.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for StreamServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn read_head(s: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 512];
    while buf.len() < 8192 {
        let n = s.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            return String::from_utf8(buf).ok();
        }
    }
    None
}

fn serve(mut s: TcpStream, hub: &Hub, token: &str, stop: &AtomicBool) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    let _ = s.set_nodelay(true);
    let Some(head) = read_head(&mut s) else {
        return;
    };
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split_whitespace();
    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let icy = lines.any(|l| {
        l.split_once(':')
            .is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case("icy-metadata") && v.trim() == "1")
    });
    let want = format!("/{token}/stream.mp3");
    // The path may carry a query (some players add one).
    if path.split('?').next() != Some(want.as_str()) {
        let _ = s
            .write_all(b"HTTP/1.0 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
        return;
    }
    if method != "GET" && method != "HEAD" {
        let _ = s.write_all(
            b"HTTP/1.0 405 Method Not Allowed\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        );
        return;
    }
    let mut resp = String::from(
        "HTTP/1.0 200 OK\r\nContent-Type: audio/mpeg\r\nicy-name: CrateDeck\r\nCache-Control: no-cache\r\nConnection: close\r\n",
    );
    if icy {
        resp.push_str(&format!("icy-metaint: {ICY_METAINT}\r\n"));
    }
    resp.push_str("\r\n");
    if s.write_all(resp.as_bytes()).is_err() || method == "HEAD" {
        return;
    }
    let rx = hub.add_client();
    let mut icy_writer = icy.then(IcyWriter::new);
    let mut out = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(chunk) => {
                let wire: &[u8] = match icy_writer.as_mut() {
                    Some(w) => {
                        out.clear();
                        w.feed(&chunk, &hub.title(), &mut out);
                        &out
                    }
                    None => &chunk,
                };
                if s.write_all(wire).is_err() {
                    return;
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Reads a stream with ICY metadata: audio bytes and the titles found.
/// (Used by the test renderer and the tests.)
#[derive(Debug, Default)]
pub struct IcyReader {
    metaint: usize,
    until_meta: usize,
    /// Audio received.
    pub audio: Vec<u8>,
    /// Titles in the order they appeared.
    pub titles: Vec<String>,
    pending: Vec<u8>,
    need_meta: Option<usize>,
}

impl IcyReader {
    /// A reader for a stream with this `icy-metaint` (0 = no metadata).
    pub fn new(metaint: usize) -> Self {
        Self {
            metaint,
            until_meta: metaint,
            ..Default::default()
        }
    }

    /// Feed received bytes.
    pub fn feed(&mut self, mut data: &[u8]) {
        if self.metaint == 0 {
            self.audio.extend_from_slice(data);
            return;
        }
        while !data.is_empty() {
            if let Some(n) = self.need_meta {
                // Inside a metadata block (n bytes of text still to come).
                let take = data.len().min(n - self.pending.len());
                self.pending.extend_from_slice(&data[..take]);
                data = &data[take..];
                if self.pending.len() == n {
                    let text = String::from_utf8_lossy(&self.pending);
                    let text = text.trim_end_matches('\0');
                    if let Some(t) = text
                        .strip_prefix("StreamTitle='")
                        .and_then(|t| t.split("';").next())
                    {
                        self.titles.push(t.to_string());
                    }
                    self.pending.clear();
                    self.need_meta = None;
                    self.until_meta = self.metaint;
                }
            } else if self.until_meta == 0 {
                let units = data[0] as usize;
                data = &data[1..];
                if units == 0 {
                    self.until_meta = self.metaint;
                } else {
                    self.need_meta = Some(units * 16);
                }
            } else {
                let n = data.len().min(self.until_meta);
                self.audio.extend_from_slice(&data[..n]);
                self.until_meta -= n;
                data = &data[n..];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_is_padded_and_counted_in_sixteens() {
        assert_eq!(icy_block(""), vec![0]);
        let b = icy_block("Abc");
        assert_eq!(b[0] as usize * 16, b.len() - 1);
        assert!(b[1..].starts_with(b"StreamTitle='Abc';"));
        // A quote in the title cannot end the field.
        let q = icy_block("Don't");
        assert!(String::from_utf8_lossy(&q[1..]).contains("Don’t"));
    }

    #[test]
    fn metadata_comes_every_metaint_bytes_and_titles_change() {
        let audio: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
        let mut w = IcyWriter::new();
        let mut wire = Vec::new();
        w.feed(&audio[..20_000], "Song A", &mut wire);
        w.feed(&audio[20_000..37_000], "Song A", &mut wire);
        w.feed(&audio[37_000..], "Song B", &mut wire);
        let mut r = IcyReader::new(ICY_METAINT);
        // Arbitrary slicing on the way.
        for c in wire.chunks(777) {
            r.feed(c);
        }
        assert_eq!(r.audio, audio, "audio comes out unchanged");
        assert_eq!(r.titles, vec!["Song A".to_string(), "Song B".to_string()]);
        // Exactly three blocks in 50 000 bytes (at 16 000, 32 000, 48 000).
        assert_eq!(
            wire.len() - audio.len(),
            icy_block("Song A").len() + 1 + icy_block("Song B").len()
        );
    }

    fn connect(addr: SocketAddr, path: &str, icy: bool) -> TcpStream {
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let h = if icy { "Icy-MetaData: 1\r\n" } else { "" };
        s.write_all(format!("GET {path} HTTP/1.0\r\nHost: x\r\n{h}\r\n").as_bytes())
            .unwrap();
        s
    }

    fn read_until_body(s: &mut TcpStream) -> (String, Vec<u8>) {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            let n = s.read(&mut tmp).unwrap();
            assert!(n > 0, "closed before the headers ended");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..i]).to_string();
                return (head, buf[i + 4..].to_vec());
            }
        }
    }

    fn wait_clients(hub: &Hub, n: usize) {
        for _ in 0..200 {
            if hub.clients() >= n {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("clients did not connect");
    }

    #[test]
    fn a_wrong_token_is_a_404_and_nothing_else_is_served() {
        let hub = Hub::new();
        let srv = StreamServer::start(Ipv4Addr::LOCALHOST, 0, hub).unwrap();
        for p in ["/wrong/stream.mp3", "/", "/etc/passwd", "/stream.mp3"] {
            let mut s = connect(srv.addr(), p, false);
            let (head, _) = read_until_body(&mut s);
            assert!(head.starts_with("HTTP/1.0 404"), "{p}: {head}");
        }
    }

    #[test]
    fn a_client_gets_the_audio_and_icy_titles() {
        let hub = Hub::new();
        hub.set_title("Erster Titel");
        let srv = StreamServer::start(Ipv4Addr::LOCALHOST, 0, hub.clone()).unwrap();
        let path = srv.url(Ipv4Addr::LOCALHOST);
        let path = path
            .split_once("//")
            .unwrap()
            .1
            .split_once('/')
            .unwrap()
            .1
            .to_string();
        let mut s = connect(srv.addr(), &format!("/{path}"), true);
        let (head, mut rest) = read_until_body(&mut s);
        assert!(head.starts_with("HTTP/1.0 200"));
        assert!(head.contains("Content-Type: audio/mpeg"));
        assert!(head.contains(&format!("icy-metaint: {ICY_METAINT}")));
        wait_clients(&hub, 1);
        let audio: Vec<u8> = (0..40_000u32).map(|i| (i % 253) as u8).collect();
        let mut r = IcyReader::new(ICY_METAINT);
        r.feed(&std::mem::take(&mut rest));
        let mut tmp = [0u8; 4096];
        let mut read_until = |r: &mut IcyReader, n: usize| {
            while r.audio.len() < n {
                let got = s.read(&mut tmp).unwrap();
                assert!(got > 0, "closed early");
                r.feed(&tmp[..got]);
            }
        };
        // The first block (after 16 000 bytes) carries the first title.
        for c in audio[..20_000].chunks(1000) {
            hub.push(c);
        }
        read_until(&mut r, 17_000);
        hub.set_title("Zweiter Titel");
        for c in audio[20_000..].chunks(1000) {
            hub.push(c);
        }
        read_until(&mut r, audio.len());
        assert_eq!(&r.audio[..audio.len()], &audio[..]);
        assert_eq!(r.titles.first().map(String::as_str), Some("Erster Titel"));
        assert!(
            r.titles.contains(&"Zweiter Titel".to_string()),
            "{:?}",
            r.titles
        );
    }

    #[test]
    fn a_client_that_does_not_keep_up_is_cut_off_and_the_others_stay() {
        let hub = Hub::with_queue(8);
        let _slow = hub.add_client(); // never read
        let fast = hub.add_client();
        for i in 0..8u8 {
            hub.push(&[i; 100]);
            // The fast one reads everything at once.
            assert_eq!(fast.try_recv().unwrap()[0], i);
        }
        assert_eq!(hub.clients(), 2, "the queue is exactly full, not over");
        hub.push(&[9; 100]);
        assert_eq!(
            hub.clients(),
            1,
            "the slow one is dropped, the fast one stays"
        );
        assert_eq!(fast.try_recv().unwrap()[0], 9);
    }

    #[test]
    fn two_clients_at_the_same_time_get_the_same_bytes() {
        use std::sync::atomic::AtomicUsize;
        let hub = Hub::new();
        let srv = StreamServer::start(Ipv4Addr::LOCALHOST, 0, hub.clone()).unwrap();
        let url = srv.url(Ipv4Addr::LOCALHOST);
        let path = format!(
            "/{}",
            url.split_once("//").unwrap().1.split_once('/').unwrap().1
        );
        let mut a = connect(srv.addr(), &path, false);
        let mut b = connect(srv.addr(), &path, false);
        let (_, ra) = read_until_body(&mut a);
        let (_, rb) = read_until_body(&mut b);
        wait_clients(&hub, 2);
        const TOTAL: usize = 300_000;
        let data: Vec<u8> = (0..TOTAL as u32).map(|i| (i % 249) as u8).collect();
        let got = [
            Arc::new(AtomicUsize::new(ra.len())),
            Arc::new(AtomicUsize::new(rb.len())),
        ];
        let readers: Vec<_> = [(a, ra), (b, rb)]
            .into_iter()
            .zip(got.iter().cloned())
            .map(|((mut s, mut buf), counter)| {
                std::thread::spawn(move || {
                    let mut tmp = [0u8; 8192];
                    while buf.len() < TOTAL {
                        let n = s.read(&mut tmp).unwrap();
                        assert!(n > 0);
                        buf.extend_from_slice(&tmp[..n]);
                        counter.store(buf.len(), Ordering::Relaxed);
                    }
                    buf
                })
            })
            .collect();
        let mut pushed = 0;
        for c in data.chunks(1500) {
            // Back-pressure instead of timing: never run far ahead of the
            // readers (their queues are limited).
            while pushed - got.iter().map(|g| g.load(Ordering::Relaxed)).min().unwrap() > 60_000 {
                std::thread::sleep(Duration::from_millis(1));
            }
            hub.push(c);
            pushed += c.len();
        }
        for r in readers {
            assert_eq!(r.join().unwrap()[..TOTAL], data[..]);
        }
    }
}
