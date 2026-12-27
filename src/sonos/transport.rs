use std::net::SocketAddrV4;

use super::soap::{self, Error, Reply, Service};
use crate::stream::TransportState;

const AV_TRANSPORT: Service = Service {
    path: "/MediaRenderer/AVTransport/Control",
    urn: "urn:schemas-upnp-org:service:AVTransport:1",
};
const INSTANCE: (&str, &str) = ("InstanceID", "0");

/// Transport control of one group, through its coordinator.
#[derive(Clone, Copy, Debug)]
pub struct Transport(SocketAddrV4);

impl Transport {
    pub fn new(coordinator: SocketAddrV4) -> Self {
        Self(coordinator)
    }

    pub fn set_uri(self, uri: &str) -> Result<(), Error> {
        let arguments = [INSTANCE, ("CurrentURI", uri), ("CurrentURIMetaData", "")];
        self.call("SetAVTransportURI", &arguments).map(drop)
    }

    pub fn play(self) -> Result<(), Error> {
        self.call("Play", &[INSTANCE, ("Speed", "1")]).map(drop)
    }

    pub fn stop(self) -> Result<(), Error> {
        self.call("Stop", &[INSTANCE]).map(drop)
    }

    pub fn uri(self) -> Result<String, Error> {
        self.call("GetMediaInfo", &[INSTANCE])?.get("CurrentURI")
    }

    pub fn state(self) -> Result<TransportState, Error> {
        let state = self
            .call("GetTransportInfo", &[INSTANCE])?
            .get("CurrentTransportState")?;
        match state.as_str() {
            "PLAYING" => Ok(TransportState::Playing),
            "PAUSED_PLAYBACK" => Ok(TransportState::Paused),
            "STOPPED" => Ok(TransportState::Stopped),
            "TRANSITIONING" => Ok(TransportState::Transitioning),
            other => Err(Error::NotSonos(format!("unknown state {other:?}"))),
        }
    }

    fn call(self, action: &'static str, arguments: &[(&str, &str)]) -> Result<Reply, Error> {
        soap::call(self.0, &AV_TRANSPORT, action, arguments)
    }
}
