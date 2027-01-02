//! One stream playing on one Sonos group, and what can be proven about it.

mod clock;

use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::time::{Duration, Instant};

use crate::sonos::{self, Transport};
use crate::stream::{
    Delivery, Kind, RendererEvidence, StreamServer, TransportState, WriteBody,
    local_address_towards,
};

use clock::Clock;
pub use clock::Timeline;

const TOLERATED_POLL_FAILURES: u32 = 3;

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub poll: Duration,
    /// How long the speaker may take to start playing.
    pub start: Duration,
    /// How long it may stall, or overrun the length of the audio, before giving up.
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
    /// It stopped playing without finishing, or never finished.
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
                     See \"Troubleshooting\" in README.md."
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

/// Audio of known size, as a complete WAV resource.
pub struct Resource {
    pub kind: Kind,
    pub bytes: u64,
    pub duration: Duration,
    pub body: Box<WriteBody>,
}

/// A stream that has been handed to a group. Dropping it before it has finished
/// stops the speaker, unless the speaker has moved on to something else.
pub struct Cast {
    transport: Transport,
    server: StreamServer,
    url: String,
    duration: Duration,
    timing: Timing,
    paused: bool,
    /// See `state()`.
    state: Option<TransportState>,
    /// The speaker has been seen playing audio that it fetched from us.
    played: bool,
    playing_for: Duration,
    last_poll: Instant,
    /// The last time the speaker was doing what it should.
    healthy: Instant,
    failed_polls: u32,
    finished: bool,
    clock: Clock,
}

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub delivery: Delivery,
    /// `None` if the speaker did not answer.
    pub state: Option<TransportState>,
    /// Within this resource. `None` if the speaker does not say.
    pub position: Option<Duration>,
    /// The speaker took all the audio and has stopped.
    pub finished: bool,
}

impl Cast {
    /// Replaces what the group led by `coordinator` is playing.
    pub fn start(
        coordinator: SocketAddrV4,
        port: u16,
        resource: Resource,
        timing: Timing,
    ) -> Result<Self, Failure> {
        let unspecified = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port);
        let local = local_address_towards(coordinator)
            .map_err(|error| Failure::Listen(unspecified, error))?;
        let address = SocketAddrV4::new(local, port);
        let server = StreamServer::start(
            address,
            *coordinator.ip(),
            resource.bytes,
            resource.kind,
            resource.body,
        )
        .map_err(|error| Failure::Listen(address, error))?;

        let transport = Transport::new(coordinator);
        let url = server.url();
        transport.set_uri(&url)?;
        let now = Instant::now();
        let cast = Self {
            transport,
            server,
            url,
            duration: resource.duration,
            timing,
            paused: false,
            state: None,
            played: false,
            playing_for: Duration::ZERO,
            last_poll: now,
            healthy: now,
            failed_polls: 0,
            finished: false,
            clock: Clock::default(),
        };
        transport.play()?;
        Ok(cast)
    }

    pub fn pause(&mut self) -> Result<(), sonos::Error> {
        if self.state != Some(TransportState::Paused) {
            self.transport.pause()?;
            self.state = None;
        }
        self.paused = true;
        self.clock = Clock::default();
        Ok(())
    }

    /// Returns false if the speaker no longer holds the paused stream. Playing
    /// would then begin at the start of the resource again.
    pub fn resume(&mut self) -> Result<bool, sonos::Error> {
        match self.transport.state()? {
            TransportState::Playing => {}
            TransportState::Paused => {
                self.transport.play()?;
                self.state = None;
            }
            TransportState::Stopped | TransportState::Transitioning => return Ok(false),
        }
        self.paused = false;
        self.clock = Clock::default();
        self.healthy = Instant::now();
        Ok(true)
    }

    /// The last state reported since our own last command, leaving out
    /// `Transitioning`.
    pub fn state(&self) -> Option<TransportState> {
        self.state
    }

    /// Whether the speaker has yet to begin, so that asking more often pays off.
    pub fn is_starting(&self) -> bool {
        !self.played && !self.paused && self.failed_polls == 0
    }

    fn ask_position(&mut self) -> Option<Duration> {
        let asked = Instant::now();
        let position = self.transport.position().unwrap_or(None);
        if let Some(position) = position
            && self.state == Some(TransportState::Playing)
            && !self.paused
        {
            self.clock.observe(asked, Instant::now(), position);
        } else {
            self.clock.missed(asked);
        }
        position
    }

    /// When asking for the position would help to measure the delay or to confirm it.
    pub fn next_probe(&mut self) -> Option<Instant> {
        self.clock.next_probe(Instant::now())
    }

    pub fn probe(&mut self) {
        self.ask_position();
    }

    /// When the beginning of this stream was heard, as far as that is known.
    pub fn timeline(&self) -> Option<Timeline> {
        self.clock.timeline()
    }

    /// Asks the speaker how it is doing. While paused, a speaker that stops is
    /// not an error, but this stream can then no longer be resumed.
    pub fn poll(&mut self) -> Result<Progress, Failure> {
        let transport = self.transport;
        let polled = transport
            .uri()
            .and_then(|uri| Ok((uri, transport.state()?)));
        let (state, position) = match polled {
            Ok((uri, _)) if uri != self.url => return Err(Failure::Replaced),
            Ok((_, state)) => {
                self.failed_polls = 0;
                // Only a convenience: playback does not depend on it.
                if state != TransportState::Playing {
                    self.clock = Clock::default();
                }
                // A change is easier to recognise without the state in between.
                if state != TransportState::Transitioning {
                    self.state = Some(state);
                }
                (Some(state), self.ask_position())
            }
            Err(error) => {
                self.failed_polls += 1;
                if self.failed_polls > TOLERATED_POLL_FAILURES {
                    return Err(error.into());
                }
                (None, None)
            }
        };
        let evidence = RendererEvidence {
            uri_accepted: true,
            pulled_bytes: self.server.sent_bytes(),
            transport: state,
        };
        let delivery = evidence.delivery();
        let now = Instant::now();
        // Playing without having fetched our audio proves nothing.
        if delivery == Delivery::FlowingAndReportedPlaying {
            self.played = true;
            self.playing_for += now - self.last_poll;
            self.healthy = now;
        } else if delivery == Delivery::Flowing && state == Some(TransportState::Paused) {
            self.healthy = now;
        }
        self.last_poll = now;

        if !self.paused {
            self.check(state, evidence)?;
        }
        Ok(Progress {
            delivery,
            state,
            position,
            finished: self.finished,
        })
    }

    fn check(
        &mut self,
        state: Option<TransportState>,
        evidence: RendererEvidence,
    ) -> Result<(), Failure> {
        // Audio shorter than this can start and end between two polls.
        let blink = self.duration < 2 * self.timing.poll && self.server.completed();
        if state == Some(TransportState::Stopped) && (self.played || blink) {
            if !self.server.completed() {
                return Err(Failure::StoppedEarly);
            }
            self.finished = true;
            return Ok(());
        }
        let stalled = self.healthy.elapsed();
        if !self.played && stalled > self.timing.start {
            return Err(match evidence.pulled_bytes {
                None => Failure::NeverFetched {
                    url: self.url.clone(),
                    refused: self.server.refused(),
                },
                Some(_) => Failure::NeverPlayed,
            });
        }
        if stalled > self.timing.grace || self.playing_for > self.duration + self.timing.grace {
            return Err(Failure::TimedOut);
        }
        Ok(())
    }
}

impl Drop for Cast {
    /// Leaves nothing pointing at a server that is about to close.
    fn drop(&mut self) {
        if !self.finished && self.transport.uri().is_ok_and(|uri| uri == self.url) {
            let _ = self.transport.stop();
        }
    }
}
