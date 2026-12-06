//! The common list of network speakers: AirPlay and UPnP/DLNA/Sonos
//! devices in one list, each device **once** with the route that works.
//! Pure logic (tested); the app fills it from the two searches.

use std::net::Ipv4Addr;

use airplay::Support;
use upnp_out::sonos::Group;
use upnp_out::{Device, Kind};

/// How CrateDeck reaches a speaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// AirPlay 1 (RAOP).
    AirPlay,
    /// Sonos over UPnP.
    Sonos,
    /// A DLNA / UPnP-AV renderer.
    Dlna,
}

impl Route {
    /// Name for the list.
    pub fn label(self) -> &'static str {
        match self {
            Route::AirPlay => "AirPlay",
            Route::Sonos => "Sonos",
            Route::Dlna => "DLNA",
        }
    }
}

/// A room of a Sonos group (own volume).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    /// UPnP id (`uuid:RINCON_…`).
    pub udn: String,
    /// Room name.
    pub name: String,
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Key for the selection: the AirPlay id, or the UPnP id.
    pub key: String,
    /// Name or room(s).
    pub name: String,
    /// Route.
    pub route: Route,
    /// Model.
    pub model: String,
    /// Address.
    pub host: Ipv4Addr,
    /// `Some(reason)` when CrateDeck cannot play to it.
    pub unsupported: Option<String>,
    /// The rooms of a Sonos group (more than one = a group).
    pub rooms: Vec<Room>,
    /// The AirPlay entry of the same device (hidden behind a Sonos row).
    pub also_airplay: Option<String>,
}

fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Is this AirPlay speaker the same physical device as the UPnP one?
/// Same address, or the same name (Sonos announces its room name on both).
pub fn same_device(a: &airplay::DeviceInfo, u: &Device) -> bool {
    a.host == u.host || {
        let (x, y) = (norm(&a.name), norm(&u.name));
        !x.is_empty() && x == y
    }
}

/// Merge both searches into one list.
///
/// * A usable Sonos device is shown once, over UPnP, with its group's rooms;
///   members of a group fold into the coordinator's row. Its AirPlay entry
///   is hidden.
/// * Another UPnP renderer that also speaks AirPlay 1 is shown as AirPlay
///   (the route that has volume, titles and tight timing); one that does
///   not, as DLNA.
/// * AirPlay speakers without a UPnP twin are listed as they are, also
///   those that are "AirPlay 2 only" (greyed out, with the reason – unless
///   `forced` names them).
pub fn merge(
    airplay: &[airplay::DeviceInfo],
    upnp: &[Device],
    groups: &[Group],
    forced: &[String],
) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let usable = |d: &airplay::DeviceInfo| d.support() == Support::Yes || forced.contains(&d.id);
    let reason = |d: &airplay::DeviceInfo| match d.support() {
        Support::Yes => None,
        Support::AirPlay2Only => Some("nur AirPlay 2".to_string()),
        Support::NoCodec => Some("Format".to_string()),
    };
    // Sonos: one row per group (or per lonely player).
    let mut done: Vec<&str> = Vec::new();
    for d in upnp.iter().filter(|d| d.kind == Kind::Sonos) {
        if done.contains(&d.uuid()) {
            continue;
        }
        let group = groups
            .iter()
            .find(|g| g.members.iter().any(|m| m.uuid == d.uuid()));
        let coordinator = group
            .and_then(|g| upnp.iter().find(|x| x.uuid() == g.coordinator))
            .unwrap_or(d);
        let rooms: Vec<Room> = match group {
            Some(g) => g
                .members
                .iter()
                .map(|m| Room {
                    udn: format!("uuid:{}", m.uuid),
                    name: m.name.clone(),
                })
                .collect(),
            None => vec![Room {
                udn: d.udn.clone(),
                name: d.name.clone(),
            }],
        };
        for r in &rooms {
            if let Some(x) = upnp.iter().find(|x| x.udn == r.udn) {
                done.push(x.uuid());
            }
        }
        done.push(d.uuid());
        rows.push(Row {
            key: coordinator.udn.clone(),
            name: match group {
                Some(g) if g.members.len() > 1 => g.label(),
                _ => coordinator.name.clone(),
            },
            route: Route::Sonos,
            model: coordinator.model.clone(),
            host: coordinator.host,
            unsupported: (!coordinator.usable()).then(|| "kein AVTransport".to_string()),
            rooms,
            also_airplay: airplay
                .iter()
                .find(|a| same_device(a, coordinator))
                .map(|a| a.id.clone()),
        });
    }
    // Other UPnP renderers.
    for d in upnp.iter().filter(|d| d.kind == Kind::Renderer) {
        if let Some(a) = airplay.iter().find(|a| same_device(a, d) && usable(a)) {
            rows.push(Row {
                key: a.id.clone(),
                name: a.name.clone(),
                route: Route::AirPlay,
                model: a.model.clone(),
                host: a.host,
                unsupported: None,
                rooms: Vec::new(),
                also_airplay: None,
            });
        } else {
            rows.push(Row {
                key: d.udn.clone(),
                name: d.name.clone(),
                route: Route::Dlna,
                model: d.model.clone(),
                host: d.host,
                unsupported: (!d.usable()).then(|| "kein AVTransport".to_string()),
                rooms: Vec::new(),
                also_airplay: None,
            });
        }
    }
    // AirPlay speakers that no UPnP row covers.
    for a in airplay {
        let covered = rows
            .iter()
            .any(|r| r.key == a.id || r.also_airplay.as_deref() == Some(a.id.as_str()))
            || upnp.iter().any(|u| same_device(a, u));
        if covered {
            continue;
        }
        rows.push(Row {
            key: a.id.clone(),
            name: a.name.clone(),
            route: Route::AirPlay,
            model: a.model.clone(),
            host: a.host,
            unsupported: if usable(a) { None } else { reason(a) },
            rooms: Vec::new(),
            also_airplay: None,
        });
    }
    rows.sort_by_key(|r| r.name.to_lowercase());
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use upnp_out::sonos::Member;

    fn ap(id: &str, name: &str, host: [u8; 4], enc: Vec<u8>) -> airplay::DeviceInfo {
        airplay::DeviceInfo {
            id: id.into(),
            name: name.into(),
            host: host.into(),
            port: 7000,
            model: "M".into(),
            codecs: vec![1],
            encryption: enc,
            password: false,
            sample_rate: 44_100,
            channels: 2,
            raw_txt: vec![],
        }
    }

    fn up(udn: &str, name: &str, host: [u8; 4], kind: Kind) -> Device {
        Device {
            udn: udn.into(),
            name: name.into(),
            model: "Sonos One".into(),
            manufacturer: String::new(),
            kind,
            host: host.into(),
            port: 1400,
            location: String::new(),
            av_transport: Some("/av".into()),
            rendering_control: Some("/rc".into()),
            zone_topology: None,
            via: None,
        }
    }

    fn group(coord: &str, members: &[(&str, &str)]) -> Group {
        Group {
            coordinator: coord.into(),
            members: members
                .iter()
                .map(|(u, n)| Member {
                    uuid: u.to_string(),
                    name: n.to_string(),
                    location: String::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn a_sonos_that_also_speaks_airplay_is_shown_once_over_upnp() {
        let airplay = [ap("AA", "Küche", [192, 168, 1, 20], vec![3])];
        let upnp = [up("uuid:RINCON_A", "Küche", [192, 168, 1, 20], Kind::Sonos)];
        let rows = merge(&airplay, &upnp, &[], &[]);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].route, Route::Sonos);
        assert_eq!(rows[0].key, "uuid:RINCON_A");
        assert_eq!(rows[0].also_airplay.as_deref(), Some("AA"));
        assert!(rows[0].unsupported.is_none());
    }

    #[test]
    fn matching_by_name_when_the_address_differs() {
        // E.g. Wi-Fi and cable address of the same player.
        let airplay = [ap("AA", "Küche", [10, 0, 0, 9], vec![3])];
        let upnp = [up("uuid:RINCON_A", "KÜCHE", [192, 168, 1, 20], Kind::Sonos)];
        assert_eq!(merge(&airplay, &upnp, &[], &[]).len(), 1);
    }

    #[test]
    fn a_group_is_one_row_with_its_rooms_led_by_the_coordinator() {
        let upnp = [
            up("uuid:RINCON_A", "Küche", [192, 168, 1, 20], Kind::Sonos),
            up(
                "uuid:RINCON_B",
                "Wohnzimmer",
                [192, 168, 1, 21],
                Kind::Sonos,
            ),
            up("uuid:RINCON_C", "Bad", [192, 168, 1, 22], Kind::Sonos),
        ];
        // B leads the group of A and B; C is alone.
        let g = [
            group(
                "RINCON_B",
                &[("RINCON_A", "Küche"), ("RINCON_B", "Wohnzimmer")],
            ),
            group("RINCON_C", &[("RINCON_C", "Bad")]),
        ];
        let rows = merge(&[], &upnp, &g, &[]);
        assert_eq!(rows.len(), 2);
        let grp = rows.iter().find(|r| r.rooms.len() == 2).unwrap();
        assert_eq!(grp.key, "uuid:RINCON_B", "music goes to the coordinator");
        assert_eq!(grp.name, "Küche + Wohnzimmer");
        assert_eq!(grp.host, std::net::Ipv4Addr::new(192, 168, 1, 21));
        let bad = rows.iter().find(|r| r.name == "Bad").unwrap();
        assert_eq!(bad.rooms.len(), 1);
    }

    #[test]
    fn a_dlna_renderer_with_working_airplay_shows_as_airplay_else_dlna() {
        let tv = up(
            "uuid:tv",
            "Wohnzimmer-TV",
            [192, 168, 1, 40],
            Kind::Renderer,
        );
        let works = [ap("TV", "Wohnzimmer-TV", [192, 168, 1, 40], vec![0, 1])];
        let rows = merge(&works, std::slice::from_ref(&tv), &[], &[]);
        assert_eq!((rows.len(), rows[0].route), (1, Route::AirPlay));
        let only2 = [ap("TV", "Wohnzimmer-TV", [192, 168, 1, 40], vec![5])];
        let rows = merge(&only2, std::slice::from_ref(&tv), &[], &[]);
        assert_eq!((rows.len(), rows[0].route), (1, Route::Dlna));
        // Forced: AirPlay 1 is tried.
        let rows = merge(&only2, &[tv], &[], &["TV".to_string()]);
        assert_eq!(rows[0].route, Route::AirPlay);
    }

    #[test]
    fn airplay_only_devices_keep_their_reason() {
        let a = [
            ap("P", "Homepod", [192, 168, 1, 50], vec![5]),
            ap("X", "Airport", [192, 168, 1, 51], vec![0, 1]),
        ];
        let rows = merge(&a, &[], &[], &[]);
        assert_eq!(rows.len(), 2);
        assert!(rows
            .iter()
            .find(|r| r.key == "P")
            .unwrap()
            .unsupported
            .is_some());
        assert!(rows
            .iter()
            .find(|r| r.key == "X")
            .unwrap()
            .unsupported
            .is_none());
        let forced = merge(&a, &[], &[], &["P".to_string()]);
        assert!(forced
            .iter()
            .find(|r| r.key == "P")
            .unwrap()
            .unsupported
            .is_none());
    }
}
