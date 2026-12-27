use std::net::SocketAddrV4;

use roxmltree::Node;

use super::soap::{self, Error, Service};
use crate::discovery::http_address;
use crate::domain::Udn;

const TOPOLOGY: Service = Service {
    path: "/ZoneGroupTopology/Control",
    urn: "urn:schemas-upnp-org:service:ZoneGroupTopology:1",
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Speaker {
    pub udn: Udn,
    pub room: String,
    pub address: SocketAddrV4,
    /// The second half of a stereo pair, a surround, a Sub or a bridge. It
    /// takes no stream of its own.
    pub hidden: bool,
    coordinator: Udn,
}

/// Every player of one Sonos system. Any one of them knows all the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Household(Vec<Speaker>);

impl Household {
    /// The speakers a person would recognise by room name.
    pub fn speakers(&self) -> impl Iterator<Item = &Speaker> {
        self.0.iter().filter(|speaker| !speaker.hidden)
    }

    pub fn at(&self, address: SocketAddrV4) -> Option<&Speaker> {
        self.0.iter().find(|speaker| speaker.address == address)
    }

    /// The player that must receive transport commands for `speaker`'s group.
    pub fn coordinator(&self, speaker: &Speaker) -> Option<&Speaker> {
        self.0.iter().find(|other| other.udn == speaker.coordinator)
    }

    /// Other rooms that will play whatever `speaker` plays.
    pub fn grouped_with(&self, speaker: &Speaker) -> Vec<&str> {
        self.speakers()
            .filter(|other| other.coordinator == speaker.coordinator && other.udn != speaker.udn)
            .map(|other| other.room.as_str())
            .filter(|room| *room != speaker.room)
            .collect()
    }
}

/// Asks the player at `address` for its whole system.
pub fn household(address: SocketAddrV4) -> Result<Household, Error> {
    let state = soap::call(address, &TOPOLOGY, "GetZoneGroupState", &[])?.get("ZoneGroupState")?;
    parse(&state, address)
}

fn parse(state: &str, asked: SocketAddrV4) -> Result<Household, Error> {
    let document = soap::parse(state)?;
    let mut speakers = Vec::new();
    for group in elements(document.root(), &["ZoneGroup"]) {
        let Some(coordinator) = group.attribute("Coordinator") else {
            continue;
        };
        speakers.extend(
            elements(group, &["ZoneGroupMember", "Satellite"])
                .filter_map(|member| speaker(member, coordinator, asked)),
        );
    }
    if speakers.is_empty() {
        return Err(Error::NotSonos("it lists no usable players".into()));
    }
    Ok(Household(speakers))
}

fn elements<'a, 'input: 'a>(
    root: Node<'a, 'input>,
    names: &'static [&'static str],
) -> impl Iterator<Item = Node<'a, 'input>> {
    root.descendants()
        .filter(|node| names.contains(&node.tag_name().name()))
}

fn speaker(member: Node<'_, '_>, coordinator: &str, asked: SocketAddrV4) -> Option<Speaker> {
    let address = http_address(member.attribute("Location")?)?;
    if !is_local(address, asked) {
        return None;
    }
    let room = member
        .attribute("ZoneName")?
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    Some(Speaker {
        udn: Udn(member.attribute("UUID")?.to_owned()),
        room,
        address,
        hidden: member.attribute("Invisible") == Some("1"),
        coordinator: Udn(coordinator.to_owned()),
    })
}

/// Keeps a hostile reply from directing our commands to the Internet. Networks
/// that use public addresses internally are covered by the shared-prefix rule.
fn is_local(address: SocketAddrV4, asked: SocketAddrV4) -> bool {
    let ip = address.ip();
    ip.is_private()
        || ip.is_link_local()
        || (ip.is_loopback() && asked.ip().is_loopback())
        || ip.octets()[..2] == asked.ip().octets()[..2]
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = r#"<ZoneGroupState><ZoneGroups>
      <ZoneGroup Coordinator="R_HALL" ID="R_HALL:1">
        <ZoneGroupMember UUID="R_HALL" ZoneName="Hall &amp; Stairs" Location="http://192.0.2.10:1400/xml/device_description.xml">
          <Satellite UUID="R_SUB" ZoneName="Hall &amp; Stairs" Location="http://192.0.2.11:1400/xml/device_description.xml" Invisible="1"/>
        </ZoneGroupMember>
        <ZoneGroupMember UUID="R_KITCHEN" ZoneName="Kitchen" Location="http://192.0.2.12:1400/xml/device_description.xml"/>
      </ZoneGroup>
      <ZoneGroup Coordinator="R_GALLERY_L" ID="R_GALLERY_L:1">
        <ZoneGroupMember UUID="R_GALLERY_R" ZoneName="Gal&#27;lery" Location="http://192.0.2.14:1400/xml/device_description.xml" Invisible="1"/>
        <ZoneGroupMember UUID="R_GALLERY_L" ZoneName="Gal&#9;lery" Location="http://192.0.2.13:1400/xml/device_description.xml"/>
      </ZoneGroup>
      <ZoneGroup Coordinator="R_EVIL" ID="R_EVIL:1">
        <ZoneGroupMember UUID="R_EVIL" ZoneName="Evil" Location="http://198.51.100.8:1400/"/>
      </ZoneGroup>
    </ZoneGroups></ZoneGroupState>"#;

    fn ip(last: u8) -> SocketAddrV4 {
        SocketAddrV4::new([192, 0, 2, last].into(), 1400)
    }

    fn parsed(state: &str) -> Result<Household, Error> {
        parse(state, ip(10))
    }

    #[test]
    fn commands_go_to_the_group_coordinator() {
        // A control character is not valid XML text, so only the tab remains.
        let home = parsed(&STATE.replace("&#27;", "")).unwrap();
        let coordinator = |last| {
            home.coordinator(home.at(ip(last)).unwrap())
                .unwrap()
                .address
        };
        assert_eq!(coordinator(12), ip(10), "grouped room");
        assert_eq!(coordinator(11), ip(10), "satellite");
        assert_eq!(coordinator(14), ip(13), "right half of a stereo pair");
        assert_eq!(coordinator(13), ip(13));
        assert_eq!(
            home.grouped_with(home.at(ip(12)).unwrap()),
            ["Hall & Stairs"]
        );
        assert!(home.grouped_with(home.at(ip(13)).unwrap()).is_empty());
    }

    #[test]
    fn lists_rooms_once_without_strangers_or_control_characters() {
        let home = parsed(&STATE.replace("&#27;", "")).unwrap();
        let rooms: Vec<_> = home.speakers().map(|s| s.room.as_str()).collect();
        assert_eq!(rooms, ["Hall & Stairs", "Kitchen", "Gal lery"]);
    }

    #[test]
    fn unusable_replies_are_errors() {
        for state in ["", "<a/>", "<ZoneGroups><ZoneGroup/></ZoneGroups>", STATE] {
            assert!(parsed(state).is_err(), "{state}");
        }
    }
}
