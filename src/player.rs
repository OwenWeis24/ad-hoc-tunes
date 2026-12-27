//! Plays a queue of local files on one Sonos group.
//!
//! One thread owns everything here. It waits for input, polls the speaker and
//! performs the effects that `Control` asks for, in order. Decoding happens on
//! the stream server's connection threads, at the pace of the speaker.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::net::SocketAddrV4;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::audio::Frame;
use crate::cast::{Cast, Failure, Resource, Timing};
use crate::control::{Command, Control, Desired, Effect, Event, EventKind, Observed, Playback};
use crate::domain::{Destination, Route, SessionId, Source, Udn};
use crate::media::{self, Track};
use crate::stream::{Delivery, Kind, TransportState, WAV_HEADER_BYTES, wav_header};

/// Going back later than this into a track restarts it instead.
const RESTART_AFTER: Duration = Duration::from_secs(3);
/// Files may state a length that is off by a little. A smaller gap at the end
/// is filled with silence; a larger one is reported.
const TOLERATED_GAP: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    PauseOrResume,
    Next,
    Previous,
    JumpTo(Duration),
    Forward(Duration),
    Back(Duration),
    Status,
    Quit,
}

/// What the user should know.
#[derive(Debug)]
pub enum Notice<'a> {
    /// A track was opened. The number counts from 1 within all the files.
    Track {
        number: usize,
        track: &'a Track,
    },
    /// The speaker reports that it is playing our audio.
    Playing(Duration),
    Paused(Duration),
    Status {
        track: &'a Track,
        position: Duration,
        paused: bool,
    },
    Unplayable {
        file: &'a Path,
        reason: media::Error,
    },
    /// This many damaged pieces of the track were replaced by silence.
    Damaged(u64),
    /// The rest of the track could not be read.
    CutShort(String),
}

pub struct Player<N> {
    files: Vec<PathBuf>,
    coordinator: SocketAddrV4,
    port: u16,
    timing: Timing,
    route: Route,
    control: Control,
    live: Option<Live>,
    opened: usize,
    notify: N,
}

/// The track that is loaded, and its stream unless it waits to be resumed.
struct Live {
    session: SessionId,
    track: Track,
    cast: Option<Cast>,
    /// Where in the track the stream begins.
    from: Duration,
    report: Arc<Mutex<Report>>,
}

/// What the decoder has met so far.
#[derive(Default)]
struct Report {
    damaged: u64,
    error: Option<String>,
}

impl<N: FnMut(Notice<'_>)> Player<N> {
    pub fn new(
        files: Vec<PathBuf>,
        speaker: Udn,
        coordinator: SocketAddrV4,
        port: u16,
        timing: Timing,
        notify: N,
    ) -> Result<Self, crate::domain::RouteError> {
        Ok(Self {
            files,
            coordinator,
            port,
            timing,
            route: Route::new(Source::LocalFiles, Destination::Renderer(speaker))?,
            control: Control::default(),
            live: None,
            opened: 0,
            notify,
        })
    }

    /// Plays every file, or until told to quit. Closing `input` only ends the
    /// remote control. Returns how many tracks could be opened.
    pub fn run(mut self, input: &Receiver<Input>) -> Result<usize, Failure> {
        self.command(Command::Start(self.route.clone(), self.files.len()))?;
        let mut next_poll = Instant::now();
        while self.control.playback().is_some() {
            let wait = next_poll.saturating_duration_since(Instant::now());
            match input.recv_timeout(wait) {
                Ok(input) => {
                    self.handle(input)?;
                    // A poll right after a command would only see the old state.
                    next_poll = Instant::now() + self.timing.poll / 4;
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => thread::sleep(wait),
            }
            self.poll()?;
            next_poll = Instant::now() + self.timing.poll;
        }
        Ok(self.opened)
    }

    fn handle(&mut self, input: Input) -> Result<(), Failure> {
        let (Some(playback), Some(live)) = (self.control.playback(), &self.live) else {
            return Ok(());
        };
        let position = playback.position;
        let seek = |to| {
            if to < live.track.duration() {
                Command::Seek(to)
            } else {
                Command::Next
            }
        };
        let command = match input {
            Input::PauseOrResume => Command::SetDesired(match playback.desired {
                Desired::Playing => Desired::Paused,
                Desired::Paused => Desired::Playing,
            }),
            Input::Next => Command::Next,
            Input::Previous if position >= RESTART_AFTER => Command::Seek(Duration::ZERO),
            Input::Previous => Command::Previous,
            Input::JumpTo(to) => seek(to),
            Input::Forward(by) => seek(position.saturating_add(by)),
            Input::Back(by) => seek(position.saturating_sub(by)),
            Input::Quit => Command::Stop,
            Input::Status => {
                (self.notify)(Notice::Status {
                    track: &live.track,
                    position,
                    paused: playback.desired == Desired::Paused,
                });
                return Ok(());
            }
        };
        self.command(command)
    }

    fn command(&mut self, command: Command) -> Result<(), Failure> {
        // A route is only refused for a new destination, which is never asked for.
        let effects = self.control.command(command).unwrap_or_default();
        self.perform(effects)
    }

    fn event(&mut self, kind: EventKind) -> Result<(), Failure> {
        let Some(session) = self.live.as_ref().map(|live| live.session) else {
            return Ok(());
        };
        let effects = self.control.event(Event { session, kind });
        self.perform(effects)
    }

    fn perform(&mut self, effects: Vec<Effect>) -> Result<(), Failure> {
        let mut effects = VecDeque::from(effects);
        while let Some(effect) = effects.pop_front() {
            match effect {
                // Dropping the stream stops the speaker if it is still ours.
                Effect::Teardown(_) => self.live = None,
                Effect::Launch {
                    session,
                    track,
                    desired,
                    from,
                    ..
                } => effects.extend(self.launch(session, track, desired, from)?),
                Effect::SetDesired(_, Desired::Paused) => self.pause()?,
                Effect::SetDesired(_, Desired::Playing) => self.resume()?,
            }
        }
        Ok(())
    }

    /// Returns what to do next if the file turns out to be unplayable.
    fn launch(
        &mut self,
        session: SessionId,
        index: usize,
        desired: Desired,
        from: Duration,
    ) -> Result<Vec<Effect>, Failure> {
        let file = &self.files[index];
        let opened = Track::open(file).and_then(|track| {
            // Checked here so that no stream is started that cannot be described.
            wav_header(track.rate(), track.frames()).map_err(media::Error::new)?;
            Ok(track)
        });
        let track = match opened {
            Ok(track) => track,
            Err(reason) => {
                (self.notify)(Notice::Unplayable { file, reason });
                let kind = EventKind::Unplayable;
                return Ok(self.control.event(Event { session, kind }));
            }
        };
        if from.is_zero() {
            self.opened += 1;
            (self.notify)(Notice::Track {
                number: index + 1,
                track: &track,
            });
        }
        self.live = Some(Live {
            session,
            track,
            cast: None,
            from,
            report: Arc::default(),
        });
        match desired {
            Desired::Playing => self.stream(from)?,
            Desired::Paused => self.paused()?,
        }
        Ok(Vec::new())
    }

    /// Starts streaming the loaded track from a position.
    fn stream(&mut self, from: Duration) -> Result<(), Failure> {
        if let Some(live) = &mut self.live {
            live.cast = None;
            live.from = from;
            let resource = resource(&live.track, from, Arc::clone(&live.report));
            live.cast = Some(Cast::start(
                self.coordinator,
                self.port,
                resource,
                self.timing,
            )?);
        }
        Ok(())
    }

    /// Pauses on the speaker. One that refuses is stopped instead, and resuming
    /// then streams again from the same position.
    fn pause(&mut self) -> Result<(), Failure> {
        if let Some(live) = &mut self.live
            && live.cast.as_mut().is_some_and(|cast| cast.pause().is_err())
        {
            live.cast = None;
            return self.paused();
        }
        Ok(())
    }

    fn resume(&mut self) -> Result<(), Failure> {
        let position = self.position();
        let cast = self.live.as_mut().and_then(|live| live.cast.as_mut());
        if cast.is_some_and(|cast| matches!(cast.resume(), Ok(true))) {
            return Ok(());
        }
        self.stream(position)
    }

    fn poll(&mut self) -> Result<(), Failure> {
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        let Some(cast) = &mut live.cast else {
            return Ok(());
        };
        let before = cast.state();
        let result = cast.poll();
        let error = lock(&live.report).error.take();
        let progress = match (result, error) {
            (Err(Failure::Replaced), _) => return Err(Failure::Replaced),
            // The file is to blame, not the speaker.
            (Err(_), Some(error)) => {
                (self.notify)(Notice::CutShort(error));
                return self.event(EventKind::Ended);
            }
            (Err(failure), None) => return Err(failure),
            (Ok(progress), error) => {
                // Kept until the speaker has played what it did receive.
                lock(&live.report).error = error;
                progress
            }
        };
        if progress.finished {
            let damaged = lock(&live.report).damaged;
            if damaged > 0 {
                (self.notify)(Notice::Damaged(damaged));
            }
            return self.event(EventKind::Ended);
        }

        let from = live.from;
        let end = live.track.duration();
        if let Some(position) = progress.position
            && progress.state != Some(TransportState::Stopped)
        {
            self.event(EventKind::Position((from + position).min(end)))?;
        }
        match progress.state {
            Some(TransportState::Playing) => {
                // Resumed by someone else, for example in the Sonos app.
                if before == Some(TransportState::Paused) {
                    self.command(Command::SetDesired(Desired::Playing))?;
                }
                if progress.delivery == Delivery::FlowingAndReportedPlaying {
                    self.playing()?;
                }
            }
            Some(TransportState::Paused) => {
                if before == Some(TransportState::Playing) {
                    self.command(Command::SetDesired(Desired::Paused))?;
                }
                if self.desired() == Some(Desired::Paused) {
                    self.paused()?;
                }
            }
            // The speaker gave up the paused stream; resuming starts a new one.
            Some(TransportState::Stopped) if self.desired() == Some(Desired::Paused) => {
                if let Some(live) = &mut self.live {
                    live.cast = None;
                }
                self.paused()?;
            }
            _ => {}
        }
        Ok(())
    }

    fn playing(&mut self) -> Result<(), Failure> {
        if self.desired() == Some(Desired::Playing) && !self.observes(&Observed::Playing) {
            let position = self.position();
            (self.notify)(Notice::Playing(position));
            self.event(EventKind::Playing)?;
        }
        Ok(())
    }

    fn paused(&mut self) -> Result<(), Failure> {
        if !self.observes(&Observed::Paused) {
            let position = self.position();
            (self.notify)(Notice::Paused(position));
            self.event(EventKind::Paused)?;
        }
        Ok(())
    }

    fn observes(&self, state: &Observed) -> bool {
        self.control
            .playback()
            .is_some_and(|playback| playback.observed == *state)
    }

    fn desired(&self) -> Option<Desired> {
        self.control.playback().map(|playback| playback.desired)
    }

    fn position(&self) -> Duration {
        let playback: Option<&Playback> = self.control.playback();
        playback.map_or(Duration::ZERO, |playback| playback.position)
    }
}

fn lock(report: &Mutex<Report>) -> std::sync::MutexGuard<'_, Report> {
    report.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The rest of a track as a WAV resource. Any part of it can be produced on its
/// own, because decoding from a position always gives the same audio.
fn resource(track: &Track, from: Duration, report: Arc<Mutex<Report>>) -> Resource {
    let rate = track.rate();
    let first = (from.as_secs_f64() * f64::from(rate.hz())) as u64;
    let first = first.min(track.frames().saturating_sub(1));
    let frames = track.frames() - first;
    let gap = u128::from(rate.hz()) * TOLERATED_GAP.as_millis() / 1000;
    let track = track.clone();
    Resource {
        kind: Kind::Stored,
        bytes: WAV_HEADER_BYTES as u64 + frames * Frame::S16LE_BYTES as u64,
        duration: Duration::from_secs_f64(frames as f64 / f64::from(rate.hz())),
        body: Box::new(move |start, out| {
            let header = wav_header(rate, frames).map_err(io::Error::other)?;
            let head = usize::try_from(start).unwrap_or(usize::MAX);
            if let Some(rest) = header.get(head..) {
                out.write_all(rest)?;
            }
            let data = start.saturating_sub(WAV_HEADER_BYTES as u64);
            let skip = data / Frame::S16LE_BYTES as u64;
            let mut out = Pcm {
                out,
                bytes: Vec::new(),
                cut: (data % Frame::S16LE_BYTES as u64) as usize,
            };
            let failed = |error: String| {
                lock(&report).error = Some(error.clone());
                io::Error::other(error)
            };

            let mut left = frames - skip.min(frames);
            let mut reader = track
                .read_from(first + skip)
                .map_err(|error| failed(error.to_string()))?;
            while left > 0 {
                let block = match reader.next_block() {
                    Ok(Some(block)) => block,
                    Ok(None) if u128::from(left) <= gap => {
                        return out.send(&vec![Frame::SILENCE; left as usize]);
                    }
                    Ok(None) => return Err(failed("the file ends too soon".into())),
                    Err(error) => return Err(failed(error.to_string())),
                };
                let count = block.len().min(usize::try_from(left).unwrap_or(usize::MAX));
                out.send(&block[..count])?;
                left -= count as u64;
                let damaged = reader.damaged();
                let mut report = lock(&report);
                report.damaged = report.damaged.max(damaged);
            }
            Ok(())
        }),
    }
}

/// Encodes frames for the network, reusing one buffer.
struct Pcm<'a> {
    out: &'a mut dyn Write,
    bytes: Vec<u8>,
    /// Bytes to leave out at the start, when a request begins inside a frame.
    cut: usize,
}

impl Pcm<'_> {
    fn send(&mut self, frames: &[Frame]) -> io::Result<()> {
        self.bytes.clear();
        self.bytes
            .extend(frames.iter().flat_map(|frame| frame.to_s16le()));
        let cut = std::mem::take(&mut self.cut);
        self.out.write_all(&self.bytes[cut..])
    }
}
