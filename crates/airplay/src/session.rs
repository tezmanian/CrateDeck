//! One RAOP session with one speaker: RTSP over TCP, audio/control/timing
//! over UDP.

use std::collections::VecDeque;
use std::io::Write;
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use rsa::RsaPublicKey;

use crate::crypto::{raop_public_key, StreamKey};
use crate::rtp::{self, Clock, Packet, RATE};
use crate::rtsp::{self, Request, Response};
use crate::sdp::{self, Announce};
use crate::txt::{Codec, DeviceInfo};
use crate::{Error, Sender};

/// Packets kept for resend requests (about 4 s).
const RESEND_KEEP: usize = 512;
/// How often sync packets go out.
const SYNC_EVERY: Duration = Duration::from_secs(1);
/// How often the session is kept alive.
const KEEPALIVE_EVERY: Duration = Duration::from_secs(15);

/// What a session needs.
#[derive(Clone)]
pub struct RaopConfig {
    /// The speaker.
    pub device: DeviceInfo,
    /// Password, if it wants one.
    pub password: Option<String>,
    /// The speaker's RSA key (the well-known RAOP key if `None`).
    pub receiver_key: Option<RsaPublicKey>,
    /// AES key and IV of the stream (shared by all speakers).
    pub stream_key: StreamKey,
    /// Target latency in seconds.
    pub latency_secs: f64,
    /// The shared time base.
    pub clock: Clock,
}

/// The AirPlay 1 sender for one speaker.
pub struct RaopSender {
    cfg: RaopConfig,
    tcp: Option<TcpStream>,
    cseq: u32,
    url: String,
    session: Option<String>,
    www_authenticate: Option<String>,
    client_id: String,
    audio: Option<UdpSocket>,
    control: Option<UdpSocket>,
    timing: Option<UdpSocket>,
    server: rtsp::Transport,
    ring: VecDeque<(u16, Vec<u8>)>,
    sent: u64,
    synced: bool,
    last_sync: Instant,
    last_keepalive: Instant,
    device_latency_frames: u32,
    codec: Codec,
    encrypted: bool,
    volume: f32,
}

impl RaopSender {
    /// A session (not connected yet).
    pub fn new(cfg: RaopConfig) -> Self {
        use rand::Rng;
        let mut rng = rand::thread_rng();
        let codec = cfg.device.codec().unwrap_or(Codec::Pcm);
        let encrypted = cfg.device.wants_encryption();
        Self {
            client_id: format!("{:016X}", rng.gen::<u64>()),
            cfg,
            tcp: None,
            cseq: 0,
            url: String::new(),
            session: None,
            www_authenticate: None,
            audio: None,
            control: None,
            timing: None,
            server: Default::default(),
            ring: VecDeque::new(),
            sent: 0,
            synced: false,
            last_sync: Instant::now(),
            last_keepalive: Instant::now(),
            device_latency_frames: 0,
            codec,
            encrypted,
            volume: 1.0,
        }
    }

    fn rpc(&mut self, mut req: Request) -> Result<Response, Error> {
        let mut retried = false;
        loop {
            self.cseq += 1;
            req.headers
                .retain(|(k, _)| !k.eq_ignore_ascii_case("Authorization"));
            if let (Some(www), Some(pw)) = (&self.www_authenticate, &self.cfg.password) {
                if let Some(a) = rtsp::authorization("CrateDeck", pw, www, &req.method, &req.uri) {
                    req.headers.push(("Authorization".into(), a));
                }
            }
            let bytes = req.encode(self.cseq);
            let tcp = self.tcp.as_mut().ok_or(Error::Io("not connected".into()))?;
            tcp.write_all(&bytes)?;
            let resp = rtsp::read_response(tcp)?;
            match resp.status {
                200 => return Ok(resp),
                401 if !retried => {
                    let www = resp.header("WWW-Authenticate").unwrap_or("").to_string();
                    if self.cfg.password.is_none() || www.is_empty() {
                        return Err(Error::Password);
                    }
                    self.www_authenticate = Some(www);
                    retried = true;
                }
                401 => return Err(Error::Password),
                453 => return Err(Error::Busy),
                s => return Err(Error::Refused(format!("{s} {}", resp.reason))),
            }
        }
    }

    fn base(&self, method: &str) -> Request {
        let mut r = Request::new(method, &self.url)
            .header(
                "User-Agent",
                concat!("CrateDeck/", env!("CARGO_PKG_VERSION")),
            )
            .header("Client-Instance", self.client_id.clone())
            .header("DACP-ID", self.client_id.clone());
        if let Some(s) = &self.session {
            r = r.header("Session", s.clone());
        }
        r
    }

    fn udp() -> Result<UdpSocket, Error> {
        let s = UdpSocket::bind("0.0.0.0:0")?;
        s.set_nonblocking(true)?;
        Ok(s)
    }

    fn send_audio_raw(&self, wire: &[u8]) {
        if let Some(a) = &self.audio {
            let _ = a.send_to(wire, (self.cfg.device.host, self.server.server_port));
        }
    }

    fn sync_now(&mut self) {
        let now = Instant::now();
        let ts = self.cfg.clock.rtp_at(now);
        let lat = (self.latency() * RATE as f64) as u32;
        let p = rtp::sync_packet(
            !self.synced,
            ts.wrapping_sub(lat),
            self.cfg.clock.ntp_at(now),
            ts,
        );
        if let Some(c) = &self.control {
            let _ = c.send_to(&p, (self.cfg.device.host, self.server.control_port));
        }
        self.synced = true;
        self.last_sync = now;
    }
}

impl Sender for RaopSender {
    fn connect(&mut self, next: &Packet) -> Result<(), Error> {
        let dev = self.cfg.device.clone();
        let tcp = TcpStream::connect_timeout(
            &SocketAddr::from((dev.host, dev.port)),
            Duration::from_secs(5),
        )?;
        tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(5)))?;
        tcp.set_nodelay(true)?;
        let local_ip = tcp.local_addr()?.ip().to_string();
        self.tcp = Some(tcp);
        self.audio = Some(Self::udp()?);
        let (control, timing) = (Self::udp()?, Self::udp()?);
        let (cport, tport) = (control.local_addr()?.port(), timing.local_addr()?.port());
        self.control = Some(control);
        self.timing = Some(timing);
        let session_id: u32 = rand::random();
        self.url = format!("rtsp://{local_ip}/{session_id}");
        self.cseq = 0;
        self.session = None;
        self.www_authenticate = None;

        self.rpc(self.base("OPTIONS"))?;
        // ANNOUNCE: codec and, if wanted, the encrypted key.
        let enc_key;
        let encryption = if self.encrypted {
            let k = self
                .cfg
                .receiver_key
                .clone()
                .unwrap_or_else(raop_public_key);
            enc_key = self
                .cfg
                .stream_key
                .encrypted_key(&k)
                .map_err(Error::Protocol)?;
            Some((enc_key.as_slice(), &self.cfg.stream_key.iv[..]))
        } else {
            None
        };
        let body = sdp::announce_sdp(&Announce {
            session: session_id as u64,
            local_ip: &local_ip,
            device_ip: &dev.host.to_string(),
            codec: self.codec,
            encryption,
        });
        let announce = self
            .base("ANNOUNCE")
            .body("application/sdp", body.into_bytes());
        self.rpc(announce)?;
        // SETUP: our ports, theirs in the answer.
        let setup = self.base("SETUP").header(
            "Transport",
            format!(
                "RTP/AVP/UDP;unicast;interleaved=0-1;mode=record;control_port={cport};timing_port={tport}"
            ),
        );
        let resp = self.rpc(setup)?;
        self.session = resp.header("Session").map(str::to_string);
        self.server = rtsp::parse_transport(resp.header("Transport").unwrap_or(""));
        if self.server.server_port == 0 {
            return Err(Error::Protocol("no audio port in the answer".into()));
        }
        // RECORD from the next packet on.
        let record = self
            .base("RECORD")
            .header("Range", "npt=0-")
            .header("RTP-Info", format!("seq={};rtptime={}", next.seq, next.ts));
        let resp = self.rpc(record)?;
        self.device_latency_frames = resp
            .header("Audio-Latency")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0);
        self.ring.clear();
        self.sent = 0;
        self.synced = false;
        self.last_keepalive = Instant::now();
        let v = self.volume;
        self.set_volume(v)?;
        self.sync_now();
        Ok(())
    }

    fn send(&mut self, p: &Packet) -> Result<(), Error> {
        let mut payload = match self.codec {
            Codec::Alac => p.alac.clone(),
            Codec::Pcm => p.pcm.clone(),
        };
        if self.encrypted {
            self.cfg.stream_key.encrypt(&mut payload);
        }
        let first = self.sent == 0;
        let wire = rtp::audio_packet(&Packet { first, ..p.clone() }, &payload);
        self.send_audio_raw(&wire);
        self.ring.push_back((p.seq, wire));
        if self.ring.len() > RESEND_KEEP {
            self.ring.pop_front();
        }
        self.sent += 1;
        Ok(())
    }

    fn set_volume(&mut self, volume: f32) -> Result<(), Error> {
        self.volume = volume;
        if self.tcp.is_none() {
            return Ok(());
        }
        let req = self
            .base("SET_PARAMETER")
            .body("text/parameters", sdp::volume_body(volume).into_bytes());
        self.rpc(req).map(|_| ())
    }

    fn set_metadata(
        &mut self,
        title: &str,
        artist: &str,
        album: &str,
        rtp_time: u32,
    ) -> Result<(), Error> {
        let req = self
            .base("SET_PARAMETER")
            .header("RTP-Info", format!("rtptime={rtp_time}"))
            .body(
                "application/x-dmap-tagged",
                sdp::dmap_track(title, artist, album),
            );
        self.rpc(req).map(|_| ())
    }

    fn service(&mut self) -> Result<(), Error> {
        let mut buf = [0u8; 2048];
        // Resend requests.
        if let Some(c) = &self.control {
            while let Ok((n, from)) = c.recv_from(&mut buf) {
                if let Some((seq, count)) = rtp::parse_resend_request(&buf[..n]) {
                    for i in 0..count {
                        let s = seq.wrapping_add(i);
                        if let Some((_, w)) = self.ring.iter().find(|(q, _)| *q == s) {
                            let _ = c.send_to(&rtp::resend_reply(w), from);
                        }
                    }
                }
            }
        }
        // Timing requests.
        if let Some(t) = &self.timing {
            while let Ok((n, from)) = t.recv_from(&mut buf) {
                let got = self.cfg.clock.ntp_at(Instant::now());
                if let Some(r) =
                    rtp::timing_reply(&buf[..n], got, self.cfg.clock.ntp_at(Instant::now()))
                {
                    let _ = t.send_to(&r, from);
                }
            }
        }
        if self.last_sync.elapsed() >= SYNC_EVERY {
            self.sync_now();
        }
        if self.last_keepalive.elapsed() >= KEEPALIVE_EVERY {
            self.last_keepalive = Instant::now();
            self.rpc(self.base("OPTIONS"))?;
        }
        Ok(())
    }

    fn latency(&self) -> f64 {
        self.cfg
            .latency_secs
            .max(self.device_latency_frames as f64 / RATE as f64)
    }

    fn close(&mut self) {
        if self.tcp.is_some() {
            let req = self.base("TEARDOWN");
            let _ = self.rpc(req);
        }
        self.tcp = None;
        self.audio = None;
        self.control = None;
        self.timing = None;
    }
}

impl Drop for RaopSender {
    fn drop(&mut self) {
        self.close();
    }
}
