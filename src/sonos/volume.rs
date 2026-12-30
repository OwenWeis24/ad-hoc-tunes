use std::net::SocketAddrV4;

use super::soap::{self, Error, Reply, Service};

const GROUP_RENDERING: Service = Service {
    path: "/MediaRenderer/GroupRenderingControl/Control",
    urn: "urn:schemas-upnp-org:service:GroupRenderingControl:1",
};
const INSTANCE: (&str, &str) = ("InstanceID", "0");

/// The volume of a whole group, from 0 to 100, through its coordinator. The
/// speakers keep their differences.
#[derive(Clone, Copy, Debug)]
pub struct GroupVolume(SocketAddrV4);

impl GroupVolume {
    pub fn new(coordinator: SocketAddrV4) -> Self {
        Self(coordinator)
    }

    pub fn get(self) -> Result<u8, Error> {
        number(&self.call("GetGroupVolume", &[INSTANCE])?, "CurrentVolume")
    }

    /// Louder or quieter by some steps. Returns the new volume.
    pub fn change(self, by: i32) -> Result<u8, Error> {
        // The speakers' differences are measured by this, for the next command.
        self.call("SnapshotGroupVolume", &[INSTANCE])?;
        let by = by.to_string();
        let arguments = [INSTANCE, ("Adjustment", by.as_str())];
        number(
            &self.call("SetRelativeGroupVolume", &arguments)?,
            "NewVolume",
        )
    }

    fn call(self, action: &'static str, arguments: &[(&str, &str)]) -> Result<Reply, Error> {
        soap::call(self.0, &GROUP_RENDERING, action, arguments)
    }
}

fn number(reply: &Reply, name: &str) -> Result<u8, Error> {
    let text = reply.get(name)?;
    text.parse()
        .map_err(|_| Error::NotSonos(format!("{name} is {text:?}")))
}
