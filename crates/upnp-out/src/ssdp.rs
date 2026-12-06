//! SSDP: finding UPnP devices with multicast `M-SEARCH` and by listening
//! to their `NOTIFY` announcements.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};

/// The SSDP multicast group and port.
pub const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);
/// SSDP port.
pub const PORT: u16 = 1900;
/// Generic UPnP-AV renderers (AV receivers, TVs, Sonos' renderer part).
pub const ST_RENDERER: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";
/// Sonos players.
pub const ST_ZONEPLAYER: &str = "urn:schemas-upnp-org:device:ZonePlayer:1";

/// The multicast search request.
pub fn msearch(st: &str, mx: u32) -> String {
    format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {GROUP}:{PORT}\r\nMAN: \"ssdp:discover\"\r\nMX: {mx}\r\nST: {st}\r\nUSER-AGENT: CrateDeck UPnP/1.1\r\n\r\n"
    )
}

/// What kind of message it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The answer to a search.
    Response,
    /// `NOTIFY ssdp:alive`.
    Alive,
    /// `NOTIFY ssdp:byebye`.
    ByeBye,
}

/// A parsed SSDP message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Kind.
    pub kind: Kind,
    /// Where the device description is.
    pub location: String,
    /// Search target or notification type.
    pub target: String,
    /// Unique service name (`uuid:…::urn:…`).
    pub usn: String,
    /// The local interface address it came in on (if known).
    pub via: Option<Ipv4Addr>,
}

impl Message {
    /// The device id (`uuid:…`) from the USN.
    pub fn udn(&self) -> &str {
        self.usn.split("::").next().unwrap_or(&self.usn)
    }

    /// A renderer or a Sonos player?
    pub fn is_renderer(&self) -> bool {
        let t = &self.target;
        t.contains("device:MediaRenderer") || t.contains("device:ZonePlayer")
    }
}

/// Parse a datagram (search answer or `NOTIFY`).
pub fn parse(datagram: &str) -> Option<Message> {
    let mut lines = datagram.split("\r\n");
    let first = lines.next()?;
    let mut kind = if first.starts_with("HTTP/1.1 200") || first.starts_with("HTTP/1.0 200") {
        Kind::Response
    } else if first.starts_with("NOTIFY") {
        Kind::Alive
    } else {
        return None;
    };
    let (mut location, mut target, mut usn, mut nts) =
        (String::new(), String::new(), String::new(), String::new());
    for l in lines {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let v = v.trim().to_string();
        match k.trim().to_ascii_lowercase().as_str() {
            "location" => location = v,
            "st" | "nt" => target = v,
            "usn" => usn = v,
            "nts" => nts = v,
            _ => {}
        }
    }
    if kind == Kind::Alive && nts.contains("byebye") {
        kind = Kind::ByeBye;
    }
    if usn.is_empty() || (location.is_empty() && kind != Kind::ByeBye) {
        return None;
    }
    Some(Message {
        kind,
        location,
        target,
        usn,
        via: None,
    })
}

/// The IPv4 addresses of this machine's interfaces that can reach a local
/// network (not loopback, not link-down).
pub fn local_interfaces() -> Vec<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(v4) if !v4.is_link_local() => Some(v4),
            _ => None,
        })
        .collect()
}

/// Which of our addresses reaches `device`? (The system picks the route; no
/// packet is sent.)
pub fn local_address_for(device: Ipv4Addr) -> Option<Ipv4Addr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((device, 9)).ok()?;
    match s.local_addr().ok()? {
        SocketAddr::V4(a) if !a.ip().is_unspecified() => Some(*a.ip()),
        _ => None,
    }
}

/// Search once: send `M-SEARCH` for each `targets` address and `st` from
/// each of the `from` addresses, and collect answers for `listen`.
pub fn search(
    targets: &[SocketAddr],
    from: &[Ipv4Addr],
    sts: &[&str],
    listen: Duration,
) -> Vec<Message> {
    let mut socks: Vec<(Ipv4Addr, UdpSocket)> = Vec::new();
    for &ip in from {
        let Ok(s) = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) else {
            continue;
        };
        if s.bind(&SocketAddrV4::new(ip, 0).into()).is_err() {
            continue;
        }
        let _ = s.set_multicast_if_v4(&ip);
        let _ = s.set_multicast_ttl_v4(2);
        let u: UdpSocket = s.into();
        let _ = u.set_read_timeout(Some(Duration::from_millis(100)));
        for t in targets {
            for st in sts {
                let _ = u.send_to(msearch(st, 2).as_bytes(), t);
            }
        }
        socks.push((ip, u));
    }
    let end = Instant::now() + listen;
    let mut out: Vec<Message> = Vec::new();
    let mut buf = [0u8; 2048];
    while Instant::now() < end {
        for (ip, u) in &socks {
            if let Ok((n, _)) = u.recv_from(&mut buf) {
                if let Some(mut m) = std::str::from_utf8(&buf[..n]).ok().and_then(parse) {
                    m.via = Some(*ip);
                    if m.is_renderer()
                        && !out.iter().any(|o| o.usn == m.usn && o.target == m.target)
                    {
                        out.push(m);
                    }
                }
            }
        }
        if socks.is_empty() {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    out
}

/// Listens for `NOTIFY` messages on the SSDP group (all interfaces).
pub struct NotifyListener {
    sock: UdpSocket,
}

impl NotifyListener {
    /// Join the group on every interface; `None` when the port is taken in a
    /// way that cannot be shared.
    pub fn open(interfaces: &[Ipv4Addr]) -> Option<Self> {
        let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
        s.set_reuse_address(true).ok()?;
        #[cfg(all(unix, not(target_os = "solaris"), not(target_os = "illumos")))]
        let _ = s.set_reuse_port(true);
        s.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, PORT).into())
            .ok()?;
        for ip in interfaces {
            let _ = s.join_multicast_v4(&GROUP, ip);
        }
        let u: UdpSocket = s.into();
        u.set_read_timeout(Some(Duration::from_millis(100))).ok()?;
        Some(Self { sock: u })
    }

    /// The next announcement of a renderer, waiting at most 100 ms.
    pub fn poll(&self) -> Option<Message> {
        let mut buf = [0u8; 2048];
        let (n, _) = self.sock.recv_from(&mut buf).ok()?;
        let m = std::str::from_utf8(&buf[..n]).ok().and_then(parse)?;
        (m.is_renderer() && m.kind != Kind::Response).then_some(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age = 1800\r\nEXT:\r\nLOCATION: http://192.168.1.20:1400/xml/device_description.xml\r\nSERVER: Linux UPnP/1.0 Sonos/70.3-88200 (ZPS9)\r\nST: urn:schemas-upnp-org:device:ZonePlayer:1\r\nUSN: uuid:RINCON_000E58AABBCC01400::urn:schemas-upnp-org:device:ZonePlayer:1\r\n\r\n";
    const ALIVE: &str = "NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nCACHE-CONTROL: max-age = 1800\r\nLOCATION: http://192.168.1.31:49152/description.xml\r\nNT: urn:schemas-upnp-org:device:MediaRenderer:1\r\nNTS: ssdp:alive\r\nUSN: uuid:1234-abcd::urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n";
    const BYE: &str = "NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nNT: urn:schemas-upnp-org:device:MediaRenderer:1\r\nNTS: ssdp:byebye\r\nUSN: uuid:1234-abcd::urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n";

    #[test]
    fn a_sonos_answer_is_parsed() {
        let m = parse(ANSWER).unwrap();
        assert_eq!(m.kind, Kind::Response);
        assert_eq!(
            m.location,
            "http://192.168.1.20:1400/xml/device_description.xml"
        );
        assert_eq!(m.udn(), "uuid:RINCON_000E58AABBCC01400");
        assert!(m.is_renderer());
    }

    #[test]
    fn notify_alive_and_byebye_are_parsed() {
        let a = parse(ALIVE).unwrap();
        assert_eq!((a.kind, a.udn()), (Kind::Alive, "uuid:1234-abcd"));
        assert_eq!(a.location, "http://192.168.1.31:49152/description.xml");
        let b = parse(BYE).unwrap();
        assert_eq!(b.kind, Kind::ByeBye);
    }

    #[test]
    fn other_traffic_is_ignored() {
        assert!(parse("M-SEARCH * HTTP/1.1\r\nHOST: x\r\n\r\n").is_none());
        assert!(parse("HTTP/1.1 200 OK\r\nST: x\r\n\r\n").is_none());
        let m = parse("NOTIFY * HTTP/1.1\r\nLOCATION: http://a/\r\nNT: upnp:rootdevice\r\nNTS: ssdp:alive\r\nUSN: uuid:x::upnp:rootdevice\r\n\r\n").unwrap();
        assert!(!m.is_renderer());
    }

    #[test]
    fn the_search_request_names_the_target() {
        let s = msearch(ST_ZONEPLAYER, 2);
        assert!(s.starts_with("M-SEARCH * HTTP/1.1\r\n"));
        assert!(s.contains("MAN: \"ssdp:discover\""));
        assert!(s.contains("ST: urn:schemas-upnp-org:device:ZonePlayer:1"));
        assert!(s.ends_with("\r\n\r\n"));
    }
}
