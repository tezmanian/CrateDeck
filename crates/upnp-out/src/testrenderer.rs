//! A renderer for tests: plays the speaker's side on this machine, the way
//! a Sonos behaves – it answers the SSDP search, serves its description,
//! takes SOAP calls (`SetAVTransportURI`, `Play`, `Stop`, volume, mute, zone
//! groups) and, after `Play`, fetches the stream itself (with
//! `Icy-MetaData: 1`) and keeps the bytes and titles it got.
//!
//! The whole path search → description → SOAP → stream can be tested without
//! a speaker. Names, ids and XML are made up after the public protocol
//! descriptions.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::device::Kind;
use crate::http;
use crate::server::IcyReader;
use crate::soap::AV_TRANSPORT;
use crate::xml::{self, escape};

/// What the renderer has seen and got.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    /// The URI it was given.
    pub uri: String,
    /// The metadata it was given.
    pub metadata: String,
    /// `PLAYING` or not.
    pub playing: bool,
    /// Volume 0..100.
    pub volume: u8,
    /// Muted.
    pub muted: bool,
    /// Audio bytes fetched from the stream.
    pub audio: Vec<u8>,
    /// ICY titles that came with it.
    pub titles: Vec<String>,
    /// Actions called, in order.
    pub calls: Vec<String>,
    /// Fail the next `SetAVTransportURI` with this UPnP error code.
    pub fail_next_set_uri: Option<u32>,
    /// The stream connection ended by itself (as when the Wi-Fi drops).
    pub stream_ended: bool,
    /// Streams fetched so far.
    pub fetches: u32,
}

/// The test renderer.
pub struct TestRenderer {
    /// HTTP address (description and control).
    pub http: SocketAddr,
    /// UDP address that answers `M-SEARCH`.
    pub ssdp: SocketAddr,
    /// What it has seen.
    pub seen: Arc<Mutex<Seen>>,
    stop: Arc<AtomicBool>,
    /// Name of the room.
    pub name: String,
    kind: Kind,
}

impl TestRenderer {
    /// Start a renderer of this kind on the loopback interface.
    pub fn start(kind: Kind, name: &str) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let http_addr = listener.local_addr()?;
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        udp.set_read_timeout(Some(Duration::from_millis(100)))?;
        let ssdp = udp.local_addr()?;
        let seen = Arc::new(Mutex::new(Seen {
            volume: 20,
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let stream_stop = Arc::new(AtomicBool::new(false));
        let (name_s, s1, st1, ss1) = (
            name.to_string(),
            seen.clone(),
            stop.clone(),
            stream_stop.clone(),
        );
        std::thread::Builder::new()
            .name("test-renderer-http".into())
            .spawn(move || {
                while !st1.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((s, _)) => {
                            let (n, se, ss) = (name_s.clone(), s1.clone(), ss1.clone());
                            let st = st1.clone();
                            std::thread::spawn(move || {
                                handle(s, kind, &n, http_addr, &se, &ss, &st)
                            });
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(10)),
                    }
                }
                ss1.store(true, Ordering::Relaxed);
            })?;
        let (st2, loc, name2) = (
            stop.clone(),
            format!("http://{http_addr}/xml/device_description.xml"),
            name.to_string(),
        );
        std::thread::Builder::new()
            .name("test-renderer-ssdp".into())
            .spawn(move || {
                let mut buf = [0u8; 2048];
                while !st2.load(Ordering::Relaxed) {
                    let Ok((n, from)) = udp.recv_from(&mut buf) else {
                        continue;
                    };
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    if !text.starts_with("M-SEARCH") {
                        continue;
                    }
                    let st = text
                        .lines()
                        .find_map(|l| l.strip_prefix("ST:").map(|v| v.trim().to_string()))
                        .unwrap_or_default();
                    let ours = match kind {
                        Kind::Sonos => st.contains("ZonePlayer") || st.contains("MediaRenderer"),
                        Kind::Renderer => st.contains("MediaRenderer"),
                    };
                    if !ours {
                        continue;
                    }
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age = 1800\r\nEXT:\r\nLOCATION: {loc}\r\nSERVER: Test UPnP/1.0 ({name2})\r\nST: {st}\r\nUSN: {}::{st}\r\n\r\n",
                        udn(kind)
                    );
                    let _ = udp.send_to(reply.as_bytes(), from);
                }
            })?;
        Ok(Self {
            http: http_addr,
            ssdp,
            seen,
            stop,
            name: name.to_string(),
            kind,
        })
    }

    /// Snapshot of what was seen.
    pub fn seen(&self) -> Seen {
        self.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Simulate a dropped connection: the stream ends, the renderer goes
    /// to `STOPPED` and fetches nothing until told to play again.
    pub fn drop_stream(&self) {
        if let Ok(mut s) = self.seen.lock() {
            s.stream_ended = true;
            s.playing = false;
        }
    }

    /// Kind.
    pub fn kind(&self) -> Kind {
        self.kind
    }
}

impl Drop for TestRenderer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn udn(kind: Kind) -> &'static str {
    match kind {
        Kind::Sonos => "uuid:RINCON_TEST00000001400",
        Kind::Renderer => "uuid:test-renderer-0001",
    }
}

fn description(kind: Kind, name: &str) -> String {
    let n = escape(name);
    let services = "<serviceList><service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/MediaRenderer/RenderingControl/Control</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/MediaRenderer/AVTransport/Control</controlURL></service></serviceList>";
    match kind {
        Kind::Sonos => format!(
            "<?xml version=\"1.0\"?><root xmlns=\"urn:schemas-upnp-org:device-1-0\" xmlns:r=\"urn:schemas-rinconnetworks-com:metadata-1-0/\"><device><deviceType>urn:schemas-upnp-org:device:ZonePlayer:1</deviceType><friendlyName>127.0.0.1 - Test Player</friendlyName><manufacturer>Sonos, Inc.</manufacturer><modelName>Test Player</modelName><UDN>{}</UDN><r:roomName>{n}</r:roomName><serviceList><service><serviceType>urn:schemas-upnp-org:service:ZoneGroupTopology:1</serviceType><controlURL>/ZoneGroupTopology/Control</controlURL></service></serviceList><deviceList><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><UDN>{}_MR</UDN>{services}</device></deviceList></device></root>",
            udn(kind),
            udn(kind)
        ),
        Kind::Renderer => format!(
            "<?xml version=\"1.0\"?><root xmlns=\"urn:schemas-upnp-org:device-1-0\"><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><friendlyName>{n}</friendlyName><manufacturer>Test</manufacturer><modelName>Test AVR</modelName><UDN>{}</UDN>{services}</device></root>",
            udn(kind)
        ),
    }
}

fn soap_ok(action: &str, service: &str, out: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action}Response xmlns:u=\"{service}\">{out}</u:{action}Response></s:Body></s:Envelope>"
    )
}

fn soap_fault(code: u32) -> String {
    format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>{code}</errorCode><errorDescription>test</errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>"
    )
}

fn respond(s: &mut TcpStream, status: &str, ctype: &str, body: &str) {
    let r = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(r.as_bytes());
}

fn handle(
    mut s: TcpStream,
    kind: Kind,
    name: &str,
    me: SocketAddr,
    seen: &Arc<Mutex<Seen>>,
    stream_stop: &Arc<AtomicBool>,
    stop: &Arc<AtomicBool>,
) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let (head_end, len) = loop {
        let Ok(n) = s.read(&mut tmp) else { return };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
            let len = head
                .lines()
                .find_map(|l| {
                    l.strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse().ok())
                })
                .unwrap_or(0usize);
            break (i + 4, len);
        }
    };
    while buf.len() < head_end + len {
        let Ok(n) = s.read(&mut tmp) else { return };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let body = String::from_utf8_lossy(&buf[head_end..]).to_string();
    let mut first = head.lines().next().unwrap_or("").split_whitespace();
    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    if method == "GET" && path == "/xml/device_description.xml" {
        respond(&mut s, "200 OK", "text/xml", &description(kind, name));
        return;
    }
    if method != "POST" {
        respond(&mut s, "404 Not Found", "text/plain", "");
        return;
    }
    let action = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .starts_with("soapaction:")
                .then(|| {
                    l.split_once(':')
                        .map(|x| x.1.trim().trim_matches('"').to_string())
                })
                .flatten()
        })
        .unwrap_or_default();
    let (service, act) = action.split_once('#').unwrap_or(("", ""));
    let doc = xml::parse(&body).ok();
    let arg = |n: &str| {
        doc.as_ref()
            .and_then(|d| d.find(n))
            .map(|x| x.text.clone())
            .unwrap_or_default()
    };
    let mut st = seen.lock().unwrap();
    st.calls.push(act.to_string());
    let out = match act {
        "SetAVTransportURI" => {
            if let Some(code) = st.fail_next_set_uri.take() {
                drop(st);
                respond(&mut s, "500 Internal Server Error", "text/xml", &soap_fault(code));
                return;
            }
            st.uri = arg("CurrentURI");
            st.metadata = arg("CurrentURIMetaData");
            String::new()
        }
        "Play" => {
            st.playing = true;
            st.stream_ended = false;
            let uri = st.uri.clone();
            drop(st);
            start_fetch(&uri, seen, stream_stop, stop);
            respond(&mut s, "200 OK", "text/xml", &soap_ok("Play", service, ""));
            return;
        }
        "Stop" => {
            st.playing = false;
            stream_stop.store(true, Ordering::Relaxed);
            String::new()
        }
        "GetTransportInfo" => format!(
            "<CurrentTransportState>{}</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus><CurrentSpeed>1</CurrentSpeed>",
            if st.playing { "PLAYING" } else { "STOPPED" }
        ),
        "GetVolume" => format!("<CurrentVolume>{}</CurrentVolume>", st.volume),
        "SetVolume" => {
            st.volume = arg("DesiredVolume").parse().unwrap_or(st.volume);
            String::new()
        }
        "GetMute" => format!("<CurrentMute>{}</CurrentMute>", u8::from(st.muted)),
        "SetMute" => {
            st.muted = arg("DesiredMute") == "1";
            String::new()
        }
        "GetZoneGroupState" => {
            let state = format!(
                "<ZoneGroups><ZoneGroup Coordinator=\"RINCON_TEST00000001400\" ID=\"RINCON_TEST00000001400:1\"><ZoneGroupMember UUID=\"RINCON_TEST00000001400\" Location=\"http://{me}/xml/device_description.xml\" ZoneName=\"{}\"/></ZoneGroup></ZoneGroups>",
                escape(name)
            );
            format!("<ZoneGroupState>{}</ZoneGroupState>", escape(&state))
        }
        _ => {
            drop(st);
            respond(&mut s, "500 Internal Server Error", "text/xml", &soap_fault(401));
            return;
        }
    };
    drop(st);
    let _ = AV_TRANSPORT;
    respond(&mut s, "200 OK", "text/xml", &soap_ok(act, service, &out));
}

/// What a renderer does after `Play`: open the stream and read it.
fn start_fetch(
    uri: &str,
    seen: &Arc<Mutex<Seen>>,
    stream_stop: &Arc<AtomicBool>,
    stop: &Arc<AtomicBool>,
) {
    let http_url = uri.replacen("x-rincon-mp3radio://", "http://", 1);
    let Some(u) = http::parse_url(&http_url) else {
        return;
    };
    stream_stop.store(false, Ordering::Relaxed);
    let (seen, ss, st) = (seen.clone(), stream_stop.clone(), stop.clone());
    std::thread::spawn(move || {
        let Ok(mut c) = TcpStream::connect((u.host.as_str(), u.port)) else {
            return;
        };
        let _ = c.set_read_timeout(Some(Duration::from_millis(200)));
        let req = format!(
            "GET {} HTTP/1.0\r\nHost: {}:{}\r\nIcy-MetaData: 1\r\nUser-Agent: Test Renderer\r\n\r\n",
            u.path, u.host, u.port
        );
        if c.write_all(req.as_bytes()).is_err() {
            return;
        }
        if let Ok(mut s) = seen.lock() {
            s.fetches += 1;
        }
        let mut head = Vec::new();
        let mut tmp = [0u8; 4096];
        let mut reader: Option<IcyReader> = None;
        while !ss.load(Ordering::Relaxed) && !st.load(Ordering::Relaxed) {
            match c.read(&mut tmp) {
                Ok(0) => {
                    if let Ok(mut s) = seen.lock() {
                        s.stream_ended = true;
                        s.playing = false;
                    }
                    return;
                }
                Ok(n) => {
                    let mut data = &tmp[..n];
                    if reader.is_none() {
                        head.extend_from_slice(data);
                        let Some(i) = head.windows(4).position(|w| w == b"\r\n\r\n") else {
                            continue;
                        };
                        let text = String::from_utf8_lossy(&head[..i]).to_lowercase();
                        if !text.starts_with("http/1.0 200") && !text.starts_with("http/1.1 200") {
                            return;
                        }
                        let metaint = text
                            .lines()
                            .find_map(|l| {
                                l.strip_prefix("icy-metaint:")
                                    .and_then(|v| v.trim().parse().ok())
                            })
                            .unwrap_or(0);
                        reader = Some(IcyReader::new(metaint));
                        let rest = head[i + 4..].to_vec();
                        head.clear();
                        if let Some(r) = reader.as_mut() {
                            r.feed(&rest);
                        }
                        data = &[];
                    }
                    if let Some(r) = reader.as_mut() {
                        r.feed(data);
                        if let Ok(mut s) = seen.lock() {
                            s.audio.extend_from_slice(&r.audio);
                            s.titles = r.titles.clone();
                        }
                        r.audio.clear();
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => return,
            }
        }
    });
}
