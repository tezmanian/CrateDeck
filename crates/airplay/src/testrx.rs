//! A receiver for tests: plays the speaker's side on the local machine –
//! RTSP over TCP, audio/control/timing over UDP. It checks the order of the
//! requests, decrypts and decodes the audio, asks for a resend, answers
//! nothing it should not, and can cut the connection in the middle. This is
//! how the sender is tested in CI without a real speaker.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rsa::{PrivateKey, PublicKey};
use sha1::Sha1;

use crate::crypto::StreamKey;
use crate::rtp;
use crate::rtsp::{self, Response};
use crate::sdp;
use crate::txt::{Codec, DeviceInfo};

/// How the test speaker behaves.
#[derive(Clone)]
pub struct TestConfig {
    /// Requires this password (Digest).
    pub password: Option<String>,
    /// Wants encrypted audio.
    pub encrypt: bool,
    /// Codec it offers.
    pub codec: Codec,
    /// The `Audio-Latency` it answers (frames).
    pub audio_latency: u32,
    /// Cut the connection after this many audio packets (first session only).
    pub cut_after_packets: Option<usize>,
    /// Pretend to lose the n-th audio packet and ask for it again.
    pub lose_packet_index: Option<usize>,
    /// Answer `ANNOUNCE` with "453 busy".
    pub busy: bool,
}

impl Default for TestConfig {
    fn default() -> Self {
        Self {
            password: None,
            encrypt: true,
            codec: Codec::Alac,
            audio_latency: 88_200,
            cut_after_packets: None,
            lose_packet_index: None,
            busy: false,
        }
    }
}

/// Everything the test speaker saw.
#[derive(Debug, Clone, Default)]
pub struct Received {
    /// Request methods in order.
    pub methods: Vec<String>,
    /// Decoded audio in time order (lost packets that never came back are missing).
    pub pcm: Vec<i16>,
    /// Volumes in dB.
    pub volumes: Vec<f32>,
    /// Titles shown: (title, artist, album).
    pub metadata: Vec<(String, String, String)>,
    /// Sync packets: (rtp audible, ntp, rtp sent).
    pub syncs: Vec<(u32, u64, u32)>,
    /// Timing answers received.
    pub timing_replies: usize,
    /// Packets that arrived as a resend.
    pub resends: usize,
    /// RTSP sessions (connections that sent `OPTIONS`).
    pub sessions: usize,
    /// 401 challenges sent.
    pub challenges: usize,
    /// Marker bit of the very first audio packet was set.
    pub first_marker: bool,
    /// Audio packets received (including resent ones).
    pub packets: usize,
    /// Codec named in the last `ANNOUNCE`.
    pub codec: String,
    /// The IV of the last `ANNOUNCE` matched the key it carried.
    pub key_ok: bool,
}

/// The running test speaker.
pub struct TestReceiver {
    /// RTSP port.
    pub port: u16,
    /// What it saw.
    pub received: Arc<Mutex<Received>>,
    key: PrivateKey,
    cfg: TestConfig,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

struct Audio {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn udp() -> UdpSocket {
    let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("test UDP socket");
    let _ = s.set_nonblocking(true);
    s
}

#[allow(clippy::too_many_arguments)]
fn audio_loop(
    audio: UdpSocket,
    control: UdpSocket,
    timing: UdpSocket,
    client_control: SocketAddr,
    client_timing: SocketAddr,
    key: Option<StreamKey>,
    codec: Codec,
    cfg: TestConfig,
    cut: Option<TcpStream>,
    first_session: bool,
    received: Arc<Mutex<Received>>,
    stop: Arc<AtomicBool>,
) {
    let mut by_ts: BTreeMap<u32, Vec<i16>> = BTreeMap::new();
    let mut first_ts: Option<u32> = None;
    let (mut count, mut last_timing) = (0usize, Instant::now() - Duration::from_secs(1));
    let mut lost: Option<u16> = None;
    let mut buf = [0u8; 4096];
    let decode = |payload: &[u8]| -> Option<Vec<i16>> {
        let mut p = payload.to_vec();
        if let Some(k) = &key {
            k.decrypt(&mut p);
        }
        match codec {
            Codec::Alac => crate::alac::decode(&p),
            Codec::Pcm => Some(crate::alac::pcm_from_be(&p)),
        }
    };
    let publish = |by_ts: &BTreeMap<u32, Vec<i16>>| {
        if let Ok(mut r) = received.lock() {
            r.pcm = by_ts.values().flatten().copied().collect();
        }
    };
    while !stop.load(Ordering::Relaxed) {
        let mut idle = true;
        while let Ok((n, _)) = audio.recv_from(&mut buf) {
            idle = false;
            let Some((seq, ts, marker)) = rtp::parse_audio_header(&buf[..n]) else {
                continue;
            };
            count += 1;
            first_ts.get_or_insert(ts);
            let rel = ts.wrapping_sub(first_ts.unwrap_or(ts));
            if let Ok(mut r) = received.lock() {
                r.packets += 1;
                if count == 1 {
                    r.first_marker = marker;
                }
            }
            if cfg.lose_packet_index == Some(count) && lost.is_none() {
                lost = Some(seq);
                let _ = control.send_to(&rtp::resend_request(seq, 1), client_control);
            } else if let Some(pcm) = decode(&buf[12..n]) {
                by_ts.insert(rel, pcm);
            }
            if first_session && cfg.cut_after_packets == Some(count) {
                publish(&by_ts);
                if let Some(t) = &cut {
                    let _ = t.shutdown(std::net::Shutdown::Both);
                }
                return;
            }
        }
        while let Ok((n, _)) = control.recv_from(&mut buf) {
            idle = false;
            if let Some(s) = rtp::parse_sync(&buf[..n]) {
                if let Ok(mut r) = received.lock() {
                    r.syncs.push(s);
                }
            } else if let Some(orig) = rtp::unwrap_resend(&buf[..n]) {
                if let Some((_, ts, _)) = rtp::parse_audio_header(orig) {
                    let rel = ts.wrapping_sub(first_ts.unwrap_or(ts));
                    if let Some(pcm) = decode(&orig[12..]) {
                        by_ts.insert(rel, pcm);
                    }
                    if let Ok(mut r) = received.lock() {
                        r.resends += 1;
                    }
                }
            }
        }
        while let Ok((n, _)) = timing.recv_from(&mut buf) {
            idle = false;
            if n >= 32 && buf[1] & 0x7F == 0x53 {
                if let Ok(mut r) = received.lock() {
                    r.timing_replies += 1;
                }
            }
        }
        if last_timing.elapsed() > Duration::from_millis(200) {
            last_timing = Instant::now();
            let _ = timing.send_to(&rtp::timing_request(1), client_timing);
            publish(&by_ts);
        }
        if idle {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    publish(&by_ts);
}

fn handle(
    mut tcp: TcpStream,
    key: &PrivateKey,
    cfg: &TestConfig,
    first_session: bool,
    received: &Arc<Mutex<Received>>,
) {
    let peer = tcp
        .peer_addr()
        .map(|a| a.ip())
        .unwrap_or(Ipv4Addr::LOCALHOST.into());
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(10)));
    let mut authed = cfg.password.is_none();
    let mut stream_key: Option<StreamKey> = None;
    let mut audio: Option<Audio> = None;
    let mut codec = cfg.codec;
    let mut session_counted = false;
    while let Ok((req, cseq)) = rtsp::read_request(&mut tcp) {
        if let Ok(mut r) = received.lock() {
            r.methods.push(req.method.clone());
            if !session_counted {
                session_counted = true;
                r.sessions += 1;
            }
        }
        let reply =
            |status: u16, reason: &str, headers: Vec<(String, String)>, tcp: &mut TcpStream| {
                use std::io::Write;
                let _ = tcp.write_all(
                    &Response {
                        status,
                        reason: reason.into(),
                        headers,
                        body: vec![],
                    }
                    .encode(cseq),
                );
            };
        if let Some(pw) = &cfg.password {
            let ok = rtsp::header_of(&req.headers, "Authorization")
                .is_some_and(|h| rtsp::check_authorization(h, pw, "raop", "n0nce", &req.method));
            if !ok {
                authed = false;
                if let Ok(mut r) = received.lock() {
                    r.challenges += 1;
                }
                reply(
                    401,
                    "Unauthorized",
                    vec![(
                        "WWW-Authenticate".into(),
                        "Digest realm=\"raop\", nonce=\"n0nce\"".into(),
                    )],
                    &mut tcp,
                );
                continue;
            }
            authed = true;
        }
        let _ = authed;
        match req.method.as_str() {
            "OPTIONS" => reply(
                200,
                "OK",
                vec![(
                    "Public".into(),
                    "ANNOUNCE, SETUP, RECORD, FLUSH, TEARDOWN, OPTIONS, SET_PARAMETER".into(),
                )],
                &mut tcp,
            ),
            "ANNOUNCE" => {
                if cfg.busy {
                    reply(453, "Not Enough Bandwidth", vec![], &mut tcp);
                    continue;
                }
                let s = sdp::parse_sdp(&String::from_utf8_lossy(&req.body));
                if let (Some(k), Some(iv)) = (&s.rsa_key, &s.iv) {
                    if let Ok(aes) = key.oaep_decrypt::<Sha1>(k) {
                        if aes.len() == 16 && iv.len() == 16 {
                            stream_key = Some(StreamKey {
                                key: aes.try_into().unwrap_or([0; 16]),
                                iv: iv.clone().try_into().unwrap_or([0; 16]),
                            });
                        }
                    }
                } else {
                    stream_key = None;
                }
                codec = if s.codec == "AppleLossless" {
                    Codec::Alac
                } else {
                    Codec::Pcm
                };
                if let Ok(mut r) = received.lock() {
                    r.codec = s.codec.clone();
                    r.key_ok = stream_key.is_some() == cfg.encrypt;
                }
                reply(200, "OK", vec![], &mut tcp);
            }
            "SETUP" => {
                let t = rtsp::header_of(&req.headers, "Transport").unwrap_or("");
                let (mut cport, mut tport) = (0u16, 0u16);
                for part in t.split(';') {
                    match part.split_once('=') {
                        Some(("control_port", v)) => cport = v.parse().unwrap_or(0),
                        Some(("timing_port", v)) => tport = v.parse().unwrap_or(0),
                        _ => {}
                    }
                }
                let (a, c, tm) = (udp(), udp(), udp());
                let ports = (
                    a.local_addr().map(|x| x.port()).unwrap_or(0),
                    c.local_addr().map(|x| x.port()).unwrap_or(0),
                    tm.local_addr().map(|x| x.port()).unwrap_or(0),
                );
                let stop = Arc::new(AtomicBool::new(false));
                let (k, cf, rc, st) = (
                    stream_key.clone(),
                    cfg.clone(),
                    received.clone(),
                    stop.clone(),
                );
                let cut = tcp.try_clone().ok();
                let (cc, ct) = (SocketAddr::new(peer, cport), SocketAddr::new(peer, tport));
                let thread = std::thread::spawn(move || {
                    audio_loop(a, c, tm, cc, ct, k, codec, cf, cut, first_session, rc, st)
                });
                audio = Some(Audio {
                    stop,
                    thread: Some(thread),
                });
                reply(
                    200,
                    "OK",
                    vec![
                        ("Session".into(), "1".into()),
                        (
                            "Transport".into(),
                            format!(
                                "RTP/AVP/UDP;unicast;mode=record;server_port={};control_port={};timing_port={}",
                                ports.0, ports.1, ports.2
                            ),
                        ),
                    ],
                    &mut tcp,
                );
            }
            "RECORD" => reply(
                200,
                "OK",
                vec![("Audio-Latency".into(), cfg.audio_latency.to_string())],
                &mut tcp,
            ),
            "SET_PARAMETER" => {
                let ct = rtsp::header_of(&req.headers, "Content-Type").unwrap_or("");
                if let Ok(mut r) = received.lock() {
                    if ct.starts_with("text/parameters") {
                        if let Some(v) = sdp::parse_volume(&String::from_utf8_lossy(&req.body)) {
                            r.volumes.push(v);
                        }
                    } else if let Some(m) = sdp::parse_dmap_track(&req.body) {
                        r.metadata.push(m);
                    }
                }
                reply(200, "OK", vec![], &mut tcp);
            }
            "TEARDOWN" => {
                reply(200, "OK", vec![], &mut tcp);
                break;
            }
            _ => reply(200, "OK", vec![], &mut tcp),
        }
    }
    drop(audio);
}

impl TestReceiver {
    /// Start listening on a free local port.
    pub fn start(cfg: TestConfig) -> Self {
        let key = test_key();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("test listener");
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let _ = listener.set_nonblocking(true);
        let received = Arc::new(Mutex::new(Received::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (k, c, r, s) = (key.clone(), cfg.clone(), received.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let mut n = 0;
            let mut handlers: Vec<JoinHandle<()>> = Vec::new();
            while !s.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((tcp, _)) => {
                        let _ = tcp.set_nonblocking(false);
                        n += 1;
                        let (k, c, r) = (k.clone(), c.clone(), r.clone());
                        handlers.push(std::thread::spawn(move || handle(tcp, &k, &c, n == 1, &r)));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
            drop(handlers);
        });
        Self {
            port,
            received,
            key,
            cfg,
            stop,
            thread: Some(thread),
        }
    }

    /// The key the sender must encrypt for.
    pub fn public_key(&self) -> PublicKey {
        self.key.to_public_key()
    }

    /// How a scan would show this speaker.
    pub fn device_info(&self) -> DeviceInfo {
        DeviceInfo {
            id: format!("TEST{:08}", self.port),
            name: "Test speaker".into(),
            host: Ipv4Addr::LOCALHOST,
            port: self.port,
            model: "Test1,1".into(),
            codecs: vec![match self.cfg.codec {
                Codec::Alac => 1,
                Codec::Pcm => 0,
            }],
            encryption: if self.cfg.encrypt {
                vec![0, 1]
            } else {
                vec![0]
            },
            password: self.cfg.password.is_some(),
            sample_rate: 44_100,
            channels: 2,
            raw_txt: Vec::new(),
        }
    }

    /// A copy of what it saw.
    pub fn snapshot(&self) -> Received {
        self.received.lock().map(|r| r.clone()).unwrap_or_default()
    }
}

impl Drop for TestReceiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A 2048-bit key for the test receivers, made once per test run (key
/// generation is slow and the tests start many receivers).
fn test_key() -> PrivateKey {
    static KEY: std::sync::OnceLock<PrivateKey> = std::sync::OnceLock::new();
    KEY.get_or_init(<PrivateKey as rsa::Generate>::generate)
        .clone()
}
