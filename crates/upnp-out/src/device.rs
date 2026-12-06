//! A speaker found by SSDP: its description (name, room, model, where its
//! services are) and, for Sonos, the zone groups.

use std::net::Ipv4Addr;
use std::time::Duration;

use crate::http;
use crate::soap::{self, Endpoint};
use crate::xml;

/// What sort of device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Sonos player (`ZonePlayer`).
    Sonos,
    /// Any other UPnP-AV / DLNA renderer.
    Renderer,
}

/// A renderer with the addresses of its services.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// Unique id (`uuid:…`).
    pub udn: String,
    /// Name to show (the room for Sonos).
    pub name: String,
    /// Model.
    pub model: String,
    /// Manufacturer.
    pub manufacturer: String,
    /// Sonos or other.
    pub kind: Kind,
    /// Address.
    pub host: Ipv4Addr,
    /// Port of the description (Sonos 1400).
    pub port: u16,
    /// Description URL.
    pub location: String,
    /// AVTransport control path.
    pub av_transport: Option<String>,
    /// RenderingControl control path.
    pub rendering_control: Option<String>,
    /// ZoneGroupTopology control path (Sonos).
    pub zone_topology: Option<String>,
    /// Which of our addresses reaches it (the stream URL is built on it).
    pub via: Option<Ipv4Addr>,
}

impl Device {
    /// `uuid:` removed (what Sonos calls the RINCON id).
    pub fn uuid(&self) -> &str {
        self.udn.strip_prefix("uuid:").unwrap_or(&self.udn)
    }

    /// The AVTransport endpoint.
    pub fn av(&self) -> Option<Endpoint> {
        self.av_transport
            .as_deref()
            .map(|p| soap::endpoint(self.host, self.port, p))
    }

    /// The RenderingControl endpoint.
    pub fn rc(&self) -> Option<Endpoint> {
        self.rendering_control
            .as_deref()
            .map(|p| soap::endpoint(self.host, self.port, p))
    }

    /// The topology endpoint (Sonos).
    pub fn topology(&self) -> Option<Endpoint> {
        self.zone_topology
            .as_deref()
            .map(|p| soap::endpoint(self.host, self.port, p))
    }

    /// Can CrateDeck play to it (an AVTransport service was found)?
    pub fn usable(&self) -> bool {
        self.av_transport.is_some()
    }
}

/// Read a device description. `location` is where it came from.
pub fn parse_description(text: &str, location: &str) -> Result<Device, String> {
    let root = xml::parse(text)?;
    let dev = root.find("device").ok_or("kein device-Element")?;
    let url = http::parse_url(location).ok_or("Adresse der Beschreibung unlesbar")?;
    let host: Ipv4Addr = url.host.parse().map_err(|_| "keine IPv4-Adresse")?;
    let dtype = dev.child_text("deviceType").unwrap_or("");
    let manufacturer = dev.child_text("manufacturer").unwrap_or("").to_string();
    let sonos = dtype.contains("ZonePlayer") || manufacturer.to_lowercase().contains("sonos");
    // Services anywhere in the tree (Sonos keeps AVTransport in an embedded
    // MediaRenderer device).
    let mut services = Vec::new();
    root.find_all("service", &mut services);
    let control = |ty: &str| {
        services
            .iter()
            .find(|s| {
                s.child_text("serviceType")
                    .is_some_and(|t| t.starts_with(ty))
            })
            .and_then(|s| s.child_text("controlURL"))
            .map(str::to_string)
    };
    let friendly = dev.child_text("friendlyName").unwrap_or("").to_string();
    // Sonos names the room in its own element.
    let room = root
        .find("roomName")
        .map(|n| n.text.clone())
        .filter(|r| !r.is_empty());
    Ok(Device {
        udn: dev.child_text("UDN").unwrap_or("").to_string(),
        name: room.unwrap_or(friendly),
        model: dev
            .child_text("modelName")
            .or_else(|| dev.child_text("modelDescription"))
            .unwrap_or("")
            .to_string(),
        manufacturer,
        kind: if sonos { Kind::Sonos } else { Kind::Renderer },
        host,
        port: url.port,
        location: location.to_string(),
        av_transport: control("urn:schemas-upnp-org:service:AVTransport"),
        rendering_control: control("urn:schemas-upnp-org:service:RenderingControl"),
        zone_topology: control("urn:schemas-upnp-org:service:ZoneGroupTopology"),
        via: crate::ssdp::local_address_for(host),
    })
}

/// Fetch and read the description at `location`.
pub fn fetch(location: &str, timeout: Duration) -> Result<Device, String> {
    let r = http::get(location, timeout).map_err(|e| e.to_string())?;
    if r.status != 200 {
        return Err(format!("HTTP {}", r.status));
    }
    parse_description(&r.text(), location)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written after the public description of the Sonos device
    /// description (a ZonePlayer root with an embedded MediaRenderer);
    /// names and ids are made up.
    pub const SONOS: &str = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0" xmlns:r="urn:schemas-rinconnetworks-com:metadata-1-0/">
 <specVersion><major>1</major><minor>0</minor></specVersion>
 <device>
  <deviceType>urn:schemas-upnp-org:device:ZonePlayer:1</deviceType>
  <friendlyName>192.168.1.20 - Sonos One</friendlyName>
  <manufacturer>Sonos, Inc.</manufacturer>
  <modelName>Sonos One</modelName>
  <UDN>uuid:RINCON_000E58AABBCC01400</UDN>
  <r:roomName>Küche</r:roomName>
  <serviceList>
   <service><serviceType>urn:schemas-upnp-org:service:ZoneGroupTopology:1</serviceType><controlURL>/ZoneGroupTopology/Control</controlURL></service>
   <service><serviceType>urn:schemas-upnp-org:service:DeviceProperties:1</serviceType><controlURL>/DeviceProperties/Control</controlURL></service>
  </serviceList>
  <deviceList>
   <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>Küche - Sonos One Media Renderer</friendlyName>
    <UDN>uuid:RINCON_000E58AABBCC01400_MR</UDN>
    <serviceList>
     <service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/MediaRenderer/RenderingControl/Control</controlURL></service>
     <service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/MediaRenderer/AVTransport/Control</controlURL></service>
    </serviceList>
   </device>
  </deviceList>
 </device>
</root>"#;

    const TV: &str = r#"<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><friendlyName>Wohnzimmer-AVR</friendlyName><manufacturer>Acme</manufacturer><modelName>AVR-7</modelName><UDN>uuid:1234-abcd</UDN><serviceList><service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/upnp/control/AVTransport1</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/upnp/control/RenderingControl1</controlURL></service></serviceList></device></root>"#;

    #[test]
    fn a_sonos_description_gives_room_services_and_kind() {
        let d = parse_description(SONOS, "http://192.168.1.20:1400/xml/device_description.xml")
            .unwrap();
        assert_eq!(d.kind, Kind::Sonos);
        assert_eq!(d.name, "Küche");
        assert_eq!(d.model, "Sonos One");
        assert_eq!(d.udn, "uuid:RINCON_000E58AABBCC01400");
        assert_eq!(d.uuid(), "RINCON_000E58AABBCC01400");
        assert_eq!(d.port, 1400);
        assert_eq!(
            d.av_transport.as_deref(),
            Some("/MediaRenderer/AVTransport/Control")
        );
        assert_eq!(
            d.rendering_control.as_deref(),
            Some("/MediaRenderer/RenderingControl/Control")
        );
        assert_eq!(
            d.zone_topology.as_deref(),
            Some("/ZoneGroupTopology/Control")
        );
        assert!(d.usable());
    }

    #[test]
    fn a_dlna_renderer_is_read_too() {
        let d = parse_description(TV, "http://192.168.1.31:49152/description.xml").unwrap();
        assert_eq!(d.kind, Kind::Renderer);
        assert_eq!(d.name, "Wohnzimmer-AVR");
        assert_eq!(d.port, 49152);
        assert!(d.zone_topology.is_none());
        assert_eq!(
            d.av_transport.as_deref(),
            Some("/upnp/control/AVTransport1")
        );
    }

    #[test]
    fn a_device_without_av_transport_is_not_usable() {
        let t = TV.replace("AVTransport", "Other");
        let d = parse_description(&t, "http://10.0.0.2:80/d.xml").unwrap();
        assert!(!d.usable());
        assert!(parse_description("<root/>", "http://10.0.0.2/").is_err());
    }
}
