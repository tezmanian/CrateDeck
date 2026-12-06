//! Sonos zone groups (`ZoneGroupTopology#GetZoneGroupState`): which rooms
//! are grouped and which player is the coordinator. Music has to be sent
//! to the coordinator.

use crate::xml;

/// One room in a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// `RINCON_…` id.
    pub uuid: String,
    /// Room name.
    pub name: String,
    /// Description URL (`http://ip:1400/xml/device_description.xml`).
    pub location: String,
}

/// A group of rooms playing the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// `RINCON_…` id of the coordinator.
    pub coordinator: String,
    /// Visible members (the coordinator among them).
    pub members: Vec<Member>,
}

impl Group {
    /// The coordinator's entry.
    pub fn coordinator_member(&self) -> Option<&Member> {
        self.members.iter().find(|m| m.uuid == self.coordinator)
    }

    /// Name to show: the rooms joined.
    pub fn label(&self) -> String {
        let mut names: Vec<&str> = self.members.iter().map(|m| m.name.as_str()).collect();
        names.sort();
        names.join(" + ")
    }
}

/// Read the `ZoneGroupState` text (already unescaped from the SOAP answer).
pub fn parse_zone_group_state(state: &str) -> Result<Vec<Group>, String> {
    let root = xml::parse(state)?;
    let mut groups = Vec::new();
    let mut zg = Vec::new();
    if root.name == "ZoneGroup" {
        zg.push(&root);
    }
    root.find_all("ZoneGroup", &mut zg);
    for g in zg {
        let members: Vec<Member> = g
            .children
            .iter()
            .filter(|c| c.name == "ZoneGroupMember")
            // Bonded players (a stereo pair's second speaker, a sub) are not
            // rooms of their own.
            .filter(|c| c.attr("Invisible") != Some("1"))
            .map(|c| Member {
                uuid: c.attr("UUID").unwrap_or("").to_string(),
                name: c.attr("ZoneName").unwrap_or("").to_string(),
                location: c.attr("Location").unwrap_or("").to_string(),
            })
            .collect();
        if !members.is_empty() {
            groups.push(Group {
                coordinator: g.attr("Coordinator").unwrap_or("").to_string(),
                members,
            });
        }
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After the public description of the format; ids and names are made up.
    const STATE: &str = r#"<ZoneGroups>
 <ZoneGroup Coordinator="RINCON_000E58AABBCC01400" ID="RINCON_000E58AABBCC01400:41">
  <ZoneGroupMember UUID="RINCON_000E58AABBCC01400" Location="http://192.168.1.20:1400/xml/device_description.xml" ZoneName="Küche" Icon="x-rincon-roomicon:kitchen" Configuration="1"/>
  <ZoneGroupMember UUID="RINCON_000E58DDEEFF01400" Location="http://192.168.1.21:1400/xml/device_description.xml" ZoneName="Wohnzimmer" Icon="x-rincon-roomicon:living"/>
  <ZoneGroupMember UUID="RINCON_000E5811223301400" Location="http://192.168.1.22:1400/xml/device_description.xml" ZoneName="Wohnzimmer" Invisible="1"/>
 </ZoneGroup>
 <ZoneGroup Coordinator="RINCON_000E5844556601400" ID="RINCON_000E5844556601400:7">
  <ZoneGroupMember UUID="RINCON_000E5844556601400" Location="http://192.168.1.23:1400/xml/device_description.xml" ZoneName="Bad"><Satellite UUID="RINCON_X"/></ZoneGroupMember>
 </ZoneGroup>
</ZoneGroups>"#;

    #[test]
    fn groups_coordinators_and_hidden_members() {
        let g = parse_zone_group_state(STATE).unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].coordinator, "RINCON_000E58AABBCC01400");
        assert_eq!(g[0].members.len(), 2, "the bonded player is not a room");
        assert_eq!(g[0].label(), "Küche + Wohnzimmer");
        assert_eq!(
            g[0].coordinator_member().unwrap().location,
            "http://192.168.1.20:1400/xml/device_description.xml"
        );
        assert_eq!(g[1].label(), "Bad");
    }

    #[test]
    fn the_wrapped_form_and_garbage() {
        let wrapped = format!("<ZoneGroupState>{STATE}</ZoneGroupState>");
        assert_eq!(parse_zone_group_state(&wrapped).unwrap().len(), 2);
        assert!(parse_zone_group_state("not xml <").is_err());
        assert!(parse_zone_group_state("<ZoneGroups/>").unwrap().is_empty());
    }
}
