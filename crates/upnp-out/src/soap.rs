//! SOAP calls to UPnP services (AVTransport, RenderingControl, Sonos'
//! ZoneGroupTopology) and what comes back, including UPnP errors in
//! plain words.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use crate::http;
use crate::xml::{self, escape};

/// AVTransport service type.
pub const AV_TRANSPORT: &str = "urn:schemas-upnp-org:service:AVTransport:1";
/// RenderingControl service type.
pub const RENDERING_CONTROL: &str = "urn:schemas-upnp-org:service:RenderingControl:1";
/// Sonos zone group topology.
pub const ZONE_TOPOLOGY: &str = "urn:schemas-upnp-org:service:ZoneGroupTopology:1";

/// A failed call.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// No connection / no answer.
    Network(String),
    /// The device answered with a UPnP error (code and the device's own text).
    Upnp {
        /// UPnP error code.
        code: u32,
        /// The device's own text.
        description: String,
    },
    /// An HTTP error without a UPnP error inside.
    Http(u16),
    /// The answer made no sense.
    Protocol(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Network(e) => write!(f, "keine Verbindung: {e}"),
            Error::Upnp { code, description } => write!(f, "{}", describe(*code, description)),
            Error::Http(s) => write!(f, "HTTP {s}"),
            Error::Protocol(e) => write!(f, "unverständliche Antwort: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// A UPnP error in words (German; the codes are from the UPnP AV and
/// Sonos documentation).
pub fn describe(code: u32, device_text: &str) -> String {
    let t = match code {
        401 => "Aktion unbekannt",
        402 => "ungültige Parameter",
        501 => "Aktion fehlgeschlagen",
        701 => "Übergang nicht möglich (der Lautsprecher spielt gerade etwas anderes oder ist nicht der Gruppen-Koordinator)",
        702 => "keine Quelle (Medium) eingelegt",
        714 => "Format wird nicht abgespielt (Stream-Typ nicht erlaubt)",
        715 => "Quelle nicht lesbar",
        716 => "Stream nicht gefunden – kann der Lautsprecher diesen Rechner erreichen (Firewall)?",
        718 => "ungültige Instanz",
        737 => "kein DNS-Server erreichbar",
        800 => "Aktion für diesen Lautsprecher nicht verfügbar",
        _ => "",
    };
    match (t.is_empty(), device_text.is_empty()) {
        (true, true) => format!("UPnP-Fehler {code}"),
        (true, false) => format!("UPnP-Fehler {code}: {device_text}"),
        (false, _) => format!("UPnP-Fehler {code}: {t}"),
    }
}

/// The SOAP envelope of an action (values are escaped).
pub fn envelope(service: &str, action: &str, args: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for (k, v) in args {
        body.push_str(&format!("<{k}>{}</{k}>", escape(v)));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">{body}</u:{action}></s:Body></s:Envelope>"
    )
}

/// Read an answer: the output arguments, or the error.
pub fn parse_answer(status: u16, body: &str) -> Result<Vec<(String, String)>, Error> {
    let doc = xml::parse(body);
    if let Ok(root) = &doc {
        if let Some(fault) = root.find("UPnPError") {
            return Err(Error::Upnp {
                code: fault
                    .child_text("errorCode")
                    .and_then(|c| c.trim().parse().ok())
                    .unwrap_or(0),
                description: fault
                    .child_text("errorDescription")
                    .unwrap_or("")
                    .to_string(),
            });
        }
    }
    if status >= 400 {
        return Err(Error::Http(status));
    }
    let root = doc.map_err(Error::Protocol)?;
    let resp = root
        .find_response()
        .ok_or_else(|| Error::Protocol("kein Antwort-Element".into()))?;
    Ok(resp
        .children
        .iter()
        .map(|c| (c.name.clone(), c.text.clone()))
        .collect())
}

impl xml::Node {
    /// The `…Response` element inside a SOAP body.
    fn find_response(&self) -> Option<&xml::Node> {
        let body = self.find("Body")?;
        body.children.iter().find(|c| c.name.ends_with("Response"))
    }
}

/// Where a service of a device is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// Address.
    pub addr: SocketAddr,
    /// Control path.
    pub path: String,
}

/// Call an action.
pub fn call(
    ep: &Endpoint,
    service: &str,
    action: &str,
    args: &[(&str, &str)],
    timeout: Duration,
) -> Result<Vec<(String, String)>, Error> {
    let body = envelope(service, action, args);
    let soap_action = format!("\"{service}#{action}\"");
    let r = http::request(
        ep.addr,
        "POST",
        &ep.addr.to_string(),
        &ep.path,
        &[
            ("Content-Type", "text/xml; charset=\"utf-8\""),
            ("SOAPACTION", &soap_action),
        ],
        body.as_bytes(),
        timeout,
    )
    .map_err(|e| Error::Network(e.to_string()))?;
    parse_answer(r.status, &r.text())
}

/// Value of an output argument.
pub fn arg<'a>(out: &'a [(String, String)], name: &str) -> Option<&'a str> {
    out.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Convenience: an endpoint from a host and a control URL (path).
pub fn endpoint(host: Ipv4Addr, port: u16, path: &str) -> Endpoint {
    Endpoint {
        addr: SocketAddr::from((host, port)),
        path: path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_envelope_escapes_arguments() {
        let e = envelope(
            AV_TRANSPORT,
            "SetAVTransportURI",
            &[
                ("InstanceID", "0"),
                ("CurrentURI", "x-rincon-mp3radio://h:1/t/stream.mp3?a=1&b=2"),
                ("CurrentURIMetaData", "<DIDL-Lite>Tom & Jerry</DIDL-Lite>"),
            ],
        );
        assert!(e.contains(
            "<u:SetAVTransportURI xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\">"
        ));
        assert!(
            e.contains("<CurrentURI>x-rincon-mp3radio://h:1/t/stream.mp3?a=1&amp;b=2</CurrentURI>")
        );
        assert!(e.contains("&lt;DIDL-Lite&gt;Tom &amp; Jerry"));
        // It is valid XML and reads back as what was put in.
        let n = xml::parse(&e).unwrap();
        assert_eq!(
            n.find("CurrentURIMetaData").unwrap().text,
            "<DIDL-Lite>Tom & Jerry</DIDL-Lite>"
        );
    }

    #[test]
    fn an_answer_gives_its_arguments() {
        let body = "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:GetTransportInfoResponse xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\"><CurrentTransportState>PLAYING</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus><CurrentSpeed>1</CurrentSpeed></u:GetTransportInfoResponse></s:Body></s:Envelope>";
        let out = parse_answer(200, body).unwrap();
        assert_eq!(arg(&out, "CurrentTransportState"), Some("PLAYING"));
    }

    #[test]
    fn upnp_errors_become_plain_words() {
        let body = "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>714</errorCode><errorDescription>Illegal MIME-type</errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>";
        let e = parse_answer(500, body).unwrap_err();
        assert_eq!(
            e,
            Error::Upnp {
                code: 714,
                description: "Illegal MIME-type".into()
            }
        );
        assert!(e.to_string().contains("Format wird nicht abgespielt"));
        assert!(describe(999, "x").contains("999"));
        assert_eq!(parse_answer(404, "not xml"), Err(Error::Http(404)));
    }
}
