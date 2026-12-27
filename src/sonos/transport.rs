use std::net::SocketAddrV4;
use std::time::Duration;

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

    /// Holds the current position, which `play` continues from.
    pub fn pause(self) -> Result<(), Error> {
        self.call("Pause", &[INSTANCE]).map(drop)
    }

    pub fn stop(self) -> Result<(), Error> {
        self.call("Stop", &[INSTANCE]).map(drop)
    }

    pub fn uri(self) -> Result<String, Error> {
        self.call("GetMediaInfo", &[INSTANCE])?.get("CurrentURI")
    }

    /// Playing time within the current resource, in whole seconds. `None` if
    /// the speaker does not know it.
    pub fn position(self) -> Result<Option<Duration>, Error> {
        let reply = self.call("GetPositionInfo", &[INSTANCE])?;
        Ok(parse_time(&reply.get("RelTime")?))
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

/// Reads `H:MM:SS`, with an optional fraction that is dropped.
fn parse_time(text: &str) -> Option<Duration> {
    let whole = text.split('.').next()?;
    let mut parts = whole.split(':').map(|part| part.parse::<u32>().ok());
    let (hours, minutes, seconds) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || minutes > 59 || seconds > 59 {
        return None;
    }
    let seconds = u64::from(hours) * 3600 + u64::from(minutes) * 60 + u64::from(seconds);
    Some(Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_positions_and_rejects_everything_else() {
        for (text, seconds) in [("0:00:00", 0), ("1:02:03", 3723), ("00:00:09.500", 9)] {
            assert_eq!(parse_time(text), Some(Duration::from_secs(seconds)));
        }
        for text in [
            "NOT_IMPLEMENTED",
            "",
            "1:02",
            "0:99:00",
            "0:00:-1",
            "0:0:0:0",
        ] {
            assert_eq!(parse_time(text), None, "{text}");
        }
    }
}
