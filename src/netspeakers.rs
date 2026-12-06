//! The list of network speakers: Sonos players (as groups with their rooms)
//! and other UPnP-AV / DLNA renderers. Pure logic (tested); the app fills it
//! from the UPnP search.

use std::net::Ipv4Addr;

use upnp_out::sonos::Group;
use upnp_out::{Device, Kind};

/// How CrateDeck reaches a speaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Sonos over UPnP.
    Sonos,
    /// A DLNA / UPnP-AV renderer.
    Dlna,
}

impl Route {
    /// Name for the list.
    pub fn label(self) -> &'static str {
        match self {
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
    /// Key for the selection: the UPnP id (of the coordinator for a group).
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
}

/// Build the list.
///
/// * A Sonos player is shown over UPnP with its group's rooms; members of
///   a group fold into the coordinator's row (music goes to the coordinator).
/// * Every other renderer is a DLNA row.
pub fn merge(upnp: &[Device], groups: &[Group]) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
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
        });
    }
    for d in upnp.iter().filter(|d| d.kind == Kind::Renderer) {
        rows.push(Row {
            key: d.udn.clone(),
            name: d.name.clone(),
            route: Route::Dlna,
            model: d.model.clone(),
            host: d.host,
            unsupported: (!d.usable()).then(|| "kein AVTransport".to_string()),
            rooms: Vec::new(),
        });
    }
    rows.sort_by_key(|r| r.name.to_lowercase());
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use upnp_out::sonos::Member;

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
    fn a_lonely_sonos_and_a_dlna_renderer_are_one_row_each() {
        let upnp = [
            up("uuid:RINCON_A", "Küche", [192, 168, 1, 20], Kind::Sonos),
            up(
                "uuid:tv",
                "Wohnzimmer-TV",
                [192, 168, 1, 40],
                Kind::Renderer,
            ),
        ];
        let rows = merge(&upnp, &[]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].route, Route::Sonos);
        assert_eq!(rows[0].key, "uuid:RINCON_A");
        assert_eq!(rows[1].route, Route::Dlna);
        assert!(rows.iter().all(|r| r.unsupported.is_none()));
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
        let rows = merge(&upnp, &g);
        assert_eq!(rows.len(), 2);
        let grp = rows.iter().find(|r| r.rooms.len() == 2).unwrap();
        assert_eq!(grp.key, "uuid:RINCON_B", "music goes to the coordinator");
        assert_eq!(grp.name, "Küche + Wohnzimmer");
        assert_eq!(grp.host, Ipv4Addr::new(192, 168, 1, 21));
        let bad = rows.iter().find(|r| r.name == "Bad").unwrap();
        assert_eq!(bad.rooms.len(), 1);
    }

    #[test]
    fn a_device_without_av_transport_is_listed_but_not_usable() {
        let mut d = up("uuid:x", "Radio", [10, 0, 0, 5], Kind::Renderer);
        d.av_transport = None;
        let rows = merge(&[d], &[]);
        assert_eq!(rows[0].unsupported.as_deref(), Some("kein AVTransport"));
    }
}
