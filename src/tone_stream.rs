//! Sends the test tone to a Sonos group and reports what can be proven about it.

use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddrV4};
use std::thread;
use std::time::{Duration, Instant};

use crate::audio::Frame;
use crate::domain::SampleRate;
use crate::sonos::{self, Transport};
use crate::stream::{
    Delivery, RendererEvidence, StreamServer, TransportState, WAV_HEADER_BYTES,
    local_address_towards,
};
use crate::test_tone::write_test_tone;

const TONE_HZ: f64 = 440.0;
const RATE: SampleRate = SampleRate::CD;
const TOLERATED_POLL_FAILURES: u32 = 3;

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub poll: Duration,
    /// How long the speaker may take to start playing.
    pub start: Duration,
    /// Extra time beyond the length of the tone before giving up.
    pub grace: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            poll: Duration::from_millis(500),
            start: Duration::from_secs(10),
            grace: Duration::from_secs(20),
        }
    }
}

#[derive(Debug)]
pub enum Failure {
    Listen(SocketAddrV4, io::Error),
    Speaker(sonos::Error),
    /// The speaker took the URL but never requested it.
    NeverFetched {
        url: String,
        refused: Option<IpAddr>,
    },
    NeverPlayed,
    StoppedEarly,
    /// Someone started something else on the speaker.
    Replaced,
    TimedOut,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Listen(address, error) => write!(f, "cannot listen on {address}: {error}"),
            Self::Speaker(error) => error.fmt(f),
            Self::NeverFetched { url, refused } => {
                write!(
                    f,
                    "the speaker accepted {url} but never connected to it.\n\
                     A firewall or NAT is probably blocking the way back. \
                     See \"When it does not work\" in README.md."
                )?;
                match refused {
                    Some(ip) => write!(f, "\nA connection from {ip} was refused: not the speaker."),
                    None => Ok(()),
                }
            }
            Self::NeverPlayed => {
                f.write_str("the speaker requested the audio but never reported playing")
            }
            Self::StoppedEarly => f.write_str("the speaker stopped before taking all the audio"),
            Self::Replaced => f.write_str("something else was started on the speaker"),
            Self::TimedOut => f.write_str("the speaker did not finish in time"),
        }
    }
}

impl std::error::Error for Failure {}

impl From<sonos::Error> for Failure {
    fn from(error: sonos::Error) -> Self {
        Self::Speaker(error)
    }
}

/// Plays `seconds` of tone on the group led by `coordinator`, replacing what it
/// was playing, and returns once the speaker has finished. Each stronger
/// level of evidence is passed to `on_delivery` once.
pub fn stream_tone(
    coordinator: SocketAddrV4,
    port: u16,
    seconds: u32,
    timing: Timing,
    mut on_delivery: impl FnMut(Delivery),
) -> Result<(), Failure> {
    let unspecified = SocketAddrV4::new(std::net::Ipv4Addr::UNSPECIFIED, port);
    let local =
        local_address_towards(coordinator).map_err(|error| Failure::Listen(unspecified, error))?;
    let address = SocketAddrV4::new(local, port);
    let frames = u64::from(seconds) * u64::from(RATE.hz());
    let server = StreamServer::start(
        address,
        *coordinator.ip(),
        WAV_HEADER_BYTES as u64 + frames * Frame::S16LE_BYTES as u64,
        Box::new(move |mut out| write_test_tone(&mut out, TONE_HZ, RATE, frames)),
    )
    .map_err(|error| Failure::Listen(address, error))?;

    let transport = Transport::new(coordinator);
    let url = server.url();
    transport.set_uri(&url)?;
    let result = transport.play().map_err(Failure::from).and_then(|()| {
        let length = Duration::from_secs(seconds.into());
        watch(transport, &server, &url, length, timing, &mut on_delivery)
    });
    // Leave nothing pointing at a server that is about to close, unless the
    // speaker has already moved on to something else.
    if result.is_err() && transport.uri().is_ok_and(|current| current == url) {
        let _ = transport.stop();
    }
    result
}

fn watch(
    transport: Transport,
    server: &StreamServer,
    url: &str,
    length: Duration,
    timing: Timing,
    on_delivery: &mut impl FnMut(Delivery),
) -> Result<(), Failure> {
    let start = Instant::now();
    let mut played = false;
    let mut failures = 0;
    let mut last = None;
    loop {
        let polled = transport
            .uri()
            .and_then(|uri| Ok((uri, transport.state()?)));
        let state = match polled {
            Ok((uri, _)) if uri != url => return Err(Failure::Replaced),
            Ok((_, state)) => {
                failures = 0;
                Some(state)
            }
            Err(error) => {
                failures += 1;
                if failures > TOLERATED_POLL_FAILURES {
                    return Err(error.into());
                }
                None
            }
        };
        let evidence = RendererEvidence {
            uri_accepted: true,
            pulled_bytes: server.sent_bytes(),
            transport: state,
        };
        let delivery = evidence.delivery();
        if last < Some(delivery) {
            on_delivery(delivery);
            last = Some(delivery);
        }

        // Playing without having fetched our audio proves nothing.
        played |= delivery == Delivery::FlowingAndReportedPlaying;
        if played && state == Some(TransportState::Stopped) {
            return if server.completed() {
                Ok(())
            } else {
                Err(Failure::StoppedEarly)
            };
        }
        if !played && start.elapsed() > timing.start {
            return Err(match evidence.pulled_bytes {
                None => Failure::NeverFetched {
                    url: url.to_owned(),
                    refused: server.refused(),
                },
                Some(_) => Failure::NeverPlayed,
            });
        }
        if start.elapsed() > length + timing.grace {
            return Err(Failure::TimedOut);
        }
        thread::sleep(timing.poll);
    }
}
