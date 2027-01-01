//! Plays a queue of local files on this computer or on one Sonos group.
//!
//! One thread owns everything here. It waits for input, polls the output and
//! performs the effects that `Control` asks for, in order. Decoding happens on
//! the threads of `output` and of the stream server, at the pace of the listener.

use std::collections::VecDeque;
use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::BuildHasher;
use std::io::{self, Write};
use std::net::SocketAddrV4;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::audio::{Frame, Spectrum};
use crate::cast::{self, Cast, Failure, Resource, Timing};
use crate::control::{Command, Control, Desired, Effect, Event, EventKind, Observed, Playback};
use crate::domain::{Destination, LocalDeviceId, Route, SampleRate, SessionId, Source, Udn};
use crate::media::{self, Reader, Track};
use crate::output::{self, Feed, Output};
use crate::stream::{Delivery, Kind, TransportState, WAV_HEADER_BYTES, wav_header};

/// Going back later than this into a track restarts it instead.
const RESTART_AFTER: Duration = Duration::from_secs(3);
/// Files may state a length that is off by a little. A smaller gap at the end
/// is filled with silence; a larger one is reported.
const TOLERATED_GAP: Duration = Duration::from_millis(100);

/// Asking the computer's own output costs nothing, so tracks can follow closely.
/// How long before the end of a track the next one is opened, so that it can
/// follow without a gap.
const PREPARE: Duration = Duration::from_secs(5);
const LOCAL_POLL: Duration = Duration::from_millis(50);

/// Where the music plays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// An output of this computer, or whichever is its default.
    Computer {
        service: output::Service,
        sink: Option<String>,
    },
    Speaker {
        udn: Udn,
        coordinator: SocketAddrV4,
        /// Where this program serves the audio.
        port: u16,
    },
}

impl Place {
    fn destination(&self) -> Destination {
        match self {
            Self::Computer { sink, .. } => {
                Destination::Local(LocalDeviceId(sink.clone().unwrap_or_default()))
            }
            Self::Speaker { udn, .. } => Destination::Renderer(udn.clone()),
        }
    }
}

/// How to play a list of files.
#[derive(Clone, Debug)]
pub struct Plan {
    pub files: Vec<PathBuf>,
    /// The order, as indexes into `files`, and where in it to begin.
    pub order: Vec<usize>,
    pub first: usize,
    pub repeat: bool,
    /// A percentage, for this computer's output only.
    pub volume: u8,
}

impl Plan {
    /// Every file once, in order.
    pub fn new(files: Vec<PathBuf>) -> Self {
        Self {
            order: (0..files.len()).collect(),
            files,
            first: 0,
            repeat: false,
            volume: output::FULL_VOLUME,
        }
    }
}

/// The numbers below `count` in random order, but with `first` at the start.
pub fn shuffled(count: usize, first: Option<usize>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    // The standard library's own hash keys are random, which is enough here.
    let random = RandomState::new();
    for last in (1..count).rev() {
        order.swap(last, (random.hash_one(last) % (last as u64 + 1)) as usize);
    }
    if let Some(place) = first.and_then(|first| order.iter().position(|i| *i == first)) {
        order.swap(0, place);
    }
    order
}

#[derive(Debug)]
pub enum Error {
    Speaker(Failure),
    Computer(output::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Speaker(failure) => failure.fmt(f),
            Self::Computer(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        Self::Speaker(failure)
    }
}

impl From<output::Error> for Error {
    fn from(error: output::Error) -> Self {
        Self::Computer(error)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    PauseOrResume,
    Next,
    Previous,
    JumpTo(Duration),
    Forward(Duration),
    Back(Duration),
    /// Plays the file with this index.
    Play(usize),
    /// Continues in another place.
    Move(Place),
    /// Replaces the order of the files.
    Order(Vec<usize>),
    Repeat(bool),
    /// A percentage. A speaker's volume is never touched.
    Volume(u8),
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
        /// What this computer makes heard now. Empty if that is not known.
        sound: &'a [Frame],
    },
    Unplayable {
        /// Counts from 1, like that of `Track`.
        number: usize,
        file: &'a Path,
        reason: media::Error,
    },
    /// This many damaged pieces of the track were replaced by silence.
    Damaged(u64),
    /// The rest of the track could not be read.
    CutShort(String),
    /// The volume of a speaker is not ours to change.
    NoVolume,
}

pub struct Player<N> {
    plan: Plan,
    place: Place,
    timing: Timing,
    route: Route,
    control: Control,
    live: Option<Live>,
    /// What follows the live track on this computer. `Some(None)`: nothing can.
    next: Option<Option<Next>>,
    opened: usize,
    notify: N,
}

/// The track that is loaded, and its stream unless it waits to be resumed.
struct Live {
    session: SessionId,
    track: Track,
    stream: Option<Stream>,
    /// Where in the track the stream begins.
    from: Duration,
    report: Arc<Mutex<Report>>,
}

/// A track that waits in the output of the one before it.
struct Next {
    index: usize,
    track: Track,
    report: Arc<Mutex<Report>>,
}

/// An output that has already begun with the next track.
struct Joined {
    output: Output,
    next: Next,
}

enum Stream {
    Speaker(Box<Cast>),
    Computer(Output),
}

impl Stream {
    fn pause(&mut self) -> Result<(), Error> {
        match self {
            Self::Speaker(cast) => Ok(cast.pause().map_err(Failure::from)?),
            Self::Computer(output) => Ok(output.set_paused(true)?),
        }
    }

    /// Returns false if it can no longer be resumed.
    fn resume(&mut self) -> Result<bool, Error> {
        match self {
            Self::Speaker(cast) => Ok(cast.resume().map_err(Failure::from)?),
            Self::Computer(output) => Ok(output.set_paused(false).map(|()| true)?),
        }
    }

    /// The last state seen, for noticing a change made by someone else.
    fn state(&self) -> Option<TransportState> {
        match self {
            Self::Speaker(cast) => cast.state(),
            Self::Computer(_) => None,
        }
    }

    fn poll(&mut self) -> Result<cast::Progress, Error> {
        match self {
            Self::Speaker(cast) => Ok(cast.poll()?),
            Self::Computer(output) => {
                let progress = output.progress()?;
                Ok(cast::Progress {
                    delivery: if progress.running {
                        Delivery::FlowingAndReportedPlaying
                    } else {
                        Delivery::Flowing
                    },
                    state: Some(match (progress.finished, progress.paused) {
                        (true, _) => TransportState::Stopped,
                        (_, true) => TransportState::Paused,
                        _ if progress.running => TransportState::Playing,
                        _ => TransportState::Transitioning,
                    }),
                    position: Some(progress.position),
                    finished: progress.finished,
                })
            }
        }
    }
}

/// What the decoder has met so far.
#[derive(Default)]
struct Report {
    damaged: u64,
    error: Option<String>,
}

impl<N: FnMut(Notice<'_>)> Player<N> {
    /// `timing` is for speakers.
    pub fn new(
        plan: Plan,
        place: Place,
        timing: Timing,
        notify: N,
    ) -> Result<Self, crate::domain::RouteError> {
        Ok(Self {
            route: Route::new(Source::LocalFiles, place.destination())?,
            plan,
            place,
            timing,
            control: Control::default(),
            live: None,
            next: None,
            opened: 0,
            notify,
        })
    }

    /// Plays every file, or until told to quit. Closing `input` only ends the
    /// remote control. Returns how many tracks could be opened.
    pub fn run(mut self, input: &Receiver<Input>) -> Result<usize, Error> {
        self.command(Command::Repeat(self.plan.repeat))?;
        let order = self.plan.order.clone();
        self.command(Command::Start(self.route.clone(), order, self.plan.first))?;
        let mut next_poll = Instant::now();
        while self.control.playback().is_some() {
            let wait = next_poll.saturating_duration_since(Instant::now());
            match input.recv_timeout(wait) {
                Ok(input) => {
                    let question = input == Input::Status;
                    self.handle(input)?;
                    if !question {
                        // A poll right after a command would only see the old state.
                        next_poll = Instant::now() + self.interval() / 4;
                    }
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => thread::sleep(wait),
            }
            self.poll()?;
            next_poll = Instant::now() + self.interval();
        }
        Ok(self.opened)
    }

    fn interval(&self) -> Duration {
        match self.place {
            Place::Computer { .. } => LOCAL_POLL,
            Place::Speaker { .. } => self.timing.poll,
        }
    }

    fn handle(&mut self, input: Input) -> Result<(), Error> {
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
            Input::Play(index) => Command::Play(index),
            Input::Move(place) => {
                let destination = place.destination();
                self.place = place;
                Command::SwitchDestination(destination)
            }
            Input::Order(mut order) => {
                order.retain(|index| *index < self.plan.files.len());
                Command::Order(order)
            }
            Input::Repeat(repeat) => Command::Repeat(repeat),
            Input::Volume(volume) => {
                self.plan.volume = volume;
                match &live.stream {
                    Some(Stream::Computer(output)) => output.set_volume(volume),
                    Some(Stream::Speaker(_)) => (self.notify)(Notice::NoVolume),
                    None => {}
                }
                return Ok(());
            }
            Input::Quit => Command::Stop,
            Input::Status => {
                let mut sound = [Frame::SILENCE; Spectrum::FRAMES];
                let known = match &live.stream {
                    Some(Stream::Computer(output)) => output.heard(&mut sound),
                    _ => false,
                };
                (self.notify)(Notice::Status {
                    track: &live.track,
                    position,
                    paused: playback.desired == Desired::Paused,
                    sound: if known { &sound } else { &[] },
                });
                return Ok(());
            }
        };
        self.command(command)
    }

    fn command(&mut self, command: Command) -> Result<(), Error> {
        // A route is only refused for a Spotify Connect device, which no place is.
        let effects = self.control.command(command).unwrap_or_default();
        self.perform(effects)?;
        // Another order may have put something else next.
        if let Some(next) = &self.next
            && next.as_ref().map(|next| next.index) != self.control.upcoming()
        {
            if let Some(Stream::Computer(output)) =
                self.live.as_ref().and_then(|live| live.stream.as_ref())
            {
                output.follow_with_nothing();
            }
            self.next = None;
        }
        Ok(())
    }

    fn event(&mut self, kind: EventKind) -> Result<(), Error> {
        let Some(session) = self.live.as_ref().map(|live| live.session) else {
            return Ok(());
        };
        let effects = self.control.event(Event { session, kind });
        self.perform(effects)
    }

    fn perform(&mut self, effects: Vec<Effect>) -> Result<(), Error> {
        self.perform_with(effects, None)
    }

    /// `joined` is used if it turns out to be what should play next.
    fn perform_with(
        &mut self,
        effects: Vec<Effect>,
        mut joined: Option<Joined>,
    ) -> Result<(), Error> {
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
                } => {
                    self.next = None;
                    let fits = desired == Desired::Playing && from.is_zero();
                    match joined.take().filter(|j| fits && j.next.index == track) {
                        Some(joined) => self.join(session, joined),
                        None => effects.extend(self.launch(session, track, desired, from)?),
                    }
                }
                Effect::SetDesired(_, Desired::Paused) => self.pause()?,
                Effect::SetDesired(_, Desired::Playing) => self.resume()?,
            }
        }
        Ok(())
    }

    /// The track plays already.
    fn join(&mut self, session: SessionId, Joined { output, next }: Joined) {
        self.opened += 1;
        (self.notify)(Notice::Track {
            number: next.index + 1,
            track: &next.track,
        });
        self.live = Some(Live {
            session,
            track: next.track,
            stream: Some(Stream::Computer(output)),
            from: Duration::ZERO,
            report: next.report,
        });
    }

    /// Hands the next track to the output shortly before the end of this one.
    /// Whatever cannot follow this way starts with a new output as usual.
    fn prepare(&mut self) {
        let position = self.position();
        let Some(live) = &self.live else { return };
        let Some(Stream::Computer(output)) = &live.stream else {
            return;
        };
        if self.next.is_some() || live.track.duration().saturating_sub(position) > PREPARE {
            return;
        }
        let next = self.control.upcoming().and_then(|index| {
            let track = Track::open(&self.plan.files[index]).ok()?;
            wav_header(track.rate(), track.frames()).ok()?;
            let report = Arc::default();
            (track.rate() == live.track.rate()).then_some(Next {
                index,
                track,
                report,
            })
        });
        if let Some(next) = &next {
            let report = Arc::clone(&next.report);
            output.follow_with(feed(&next.track, Duration::ZERO, report));
        }
        self.next = Some(next);
    }

    /// Returns what to do next if the file turns out to be unplayable.
    fn launch(
        &mut self,
        session: SessionId,
        index: usize,
        desired: Desired,
        from: Duration,
    ) -> Result<Vec<Effect>, Error> {
        let file = &self.plan.files[index];
        let opened = Track::open(file).and_then(|track| {
            // Checked here so that no stream is started that cannot be described.
            wav_header(track.rate(), track.frames()).map_err(media::Error::new)?;
            Ok(track)
        });
        let track = match opened {
            Ok(track) => track,
            Err(reason) => {
                let number = index + 1;
                (self.notify)(Notice::Unplayable {
                    number,
                    file,
                    reason,
                });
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
            stream: None,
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
    fn stream(&mut self, from: Duration) -> Result<(), Error> {
        if let Some(live) = &mut self.live {
            // Ended first: a speaker's stream holds the port.
            live.stream = None;
            live.from = from;
            let report = Arc::clone(&live.report);
            live.stream = Some(match &self.place {
                Place::Speaker {
                    coordinator, port, ..
                } => {
                    let resource = resource(&live.track, from, report);
                    Stream::Speaker(Box::new(Cast::start(
                        *coordinator,
                        *port,
                        resource,
                        self.timing,
                    )?))
                }
                Place::Computer { service, sink } => Stream::Computer(Output::start(
                    service,
                    sink.as_deref(),
                    live.track.rate(),
                    self.plan.volume,
                    feed(&live.track, from, report),
                )?),
            });
        }
        Ok(())
    }

    /// Pauses on the speaker. One that refuses is stopped instead, and resuming
    /// then streams again from the same position.
    fn pause(&mut self) -> Result<(), Error> {
        if let Some(live) = &mut self.live
            && live.stream.as_mut().is_some_and(|s| s.pause().is_err())
        {
            live.stream = None;
            return self.paused();
        }
        Ok(())
    }

    fn resume(&mut self) -> Result<(), Error> {
        let position = self.position();
        let stream = self.live.as_mut().and_then(|live| live.stream.as_mut());
        if stream.is_some_and(|stream| matches!(stream.resume(), Ok(true))) {
            return Ok(());
        }
        self.stream(position)
    }

    fn poll(&mut self) -> Result<(), Error> {
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        let Some(stream) = &mut live.stream else {
            return Ok(());
        };
        let before = stream.state();
        let result = stream.poll();
        let error = lock(&live.report).error.take();
        let progress = match (result, error) {
            (Err(error @ Error::Speaker(Failure::Replaced)), _) => return Err(error),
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
            let Report { damaged, error } = std::mem::take(&mut *lock(&live.report));
            if damaged > 0 {
                (self.notify)(Notice::Damaged(damaged));
            }
            // The computer's output plays what there was and then finishes.
            if let Some(error) = error {
                (self.notify)(Notice::CutShort(error));
            }
            return self.ended();
        }

        let from = live.from;
        let end = live.track.duration();
        let playing = progress.state == Some(TransportState::Playing);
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
                    live.stream = None;
                }
                self.paused()?;
            }
            _ => {}
        }
        if playing {
            self.prepare();
        }
        Ok(())
    }

    fn ended(&mut self) -> Result<(), Error> {
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        let session = live.session;
        let mut joined = None;
        if let Some(Stream::Computer(output)) = &mut live.stream
            && output.advance()
            && let Some(Some(next)) = self.next.take()
            && let Some(Stream::Computer(output)) = live.stream.take()
        {
            joined = Some(Joined { output, next });
        }
        let kind = EventKind::Ended;
        let effects = self.control.event(Event { session, kind });
        self.perform_with(effects, joined)
    }

    fn playing(&mut self) -> Result<(), Error> {
        if self.desired() == Some(Desired::Playing) && !self.observes(&Observed::Playing) {
            let position = self.position();
            (self.notify)(Notice::Playing(position));
            self.event(EventKind::Playing)?;
        }
        Ok(())
    }

    fn paused(&mut self) -> Result<(), Error> {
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

/// The rest of a track: at most what it states as its length, with a small gap
/// at the end filled.
struct Rest {
    reader: Reader,
    left: u64,
    gap: u64,
    report: Arc<Mutex<Report>>,
}

impl Rest {
    fn open(
        track: &Track,
        first: u64,
        left: u64,
        report: &Arc<Mutex<Report>>,
    ) -> Result<Self, String> {
        let gap = u64::from(track.rate().hz()) * TOLERATED_GAP.as_millis() as u64 / 1000;
        match track.read_from(first) {
            Ok(reader) => Ok(Self {
                reader,
                left,
                gap,
                report: Arc::clone(report),
            }),
            Err(error) => Err(failed(report, error.to_string())),
        }
    }

    /// Appends the next frames. Returns false at the end.
    fn next(&mut self, out: &mut Vec<Frame>) -> Result<bool, String> {
        if self.left == 0 {
            return Ok(false);
        }
        let limit = usize::try_from(self.left).unwrap_or(usize::MAX);
        let count = match self.reader.next_block() {
            Ok(Some(block)) => {
                let count = block.len().min(limit);
                out.extend(&block[..count]);
                count
            }
            Ok(None) if self.left <= self.gap => {
                out.resize(out.len() + limit, Frame::SILENCE);
                limit
            }
            Ok(None) => return Err(failed(&self.report, "the file ends too soon".into())),
            Err(error) => return Err(failed(&self.report, error.to_string())),
        };
        self.left -= count as u64;
        let mut report = lock(&self.report);
        report.damaged = report.damaged.max(self.reader.damaged());
        Ok(true)
    }
}

fn failed(report: &Mutex<Report>, error: String) -> String {
    lock(report).error = Some(error.clone());
    error
}

/// The first frame at a position, and how many there are from there on.
fn rest_from(track: &Track, from: Duration) -> (u64, u64) {
    let first = (from.as_secs_f64() * f64::from(track.rate().hz())) as u64;
    let first = first.min(track.frames().saturating_sub(1));
    (first, track.frames() - first)
}

/// The rest of a track for this computer's output.
fn feed(track: &Track, from: Duration, report: Arc<Mutex<Report>>) -> Box<Feed> {
    let (first, frames) = rest_from(track, from);
    let track = track.clone();
    let mut rest = None;
    Box::new(move |out| {
        // Opened here, on the output's own thread.
        let rest = rest.get_or_insert_with(|| Rest::open(&track, first, frames, &report));
        rest.as_mut().is_ok_and(|rest| rest.next(out) == Ok(true))
    })
}

/// The rest of a track as a WAV resource. Any part of it can be produced on its
/// own, because decoding from a position always gives the same audio.
fn resource(track: &Track, from: Duration, report: Arc<Mutex<Report>>) -> Resource {
    let rate: SampleRate = track.rate();
    let (first, frames) = rest_from(track, from);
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
            let left = frames - skip.min(frames);
            let mut rest =
                Rest::open(&track, first + skip, left, &report).map_err(io::Error::other)?;
            let mut block = Vec::new();
            while rest.next(&mut block).map_err(io::Error::other)? {
                out.send(&block)?;
                block.clear();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shuffling_keeps_every_track_and_the_first() {
        let order = shuffled(50, Some(7));
        assert_eq!(order[0], 7);
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..50).collect::<Vec<_>>());
        assert_ne!(order, shuffled(50, Some(7)));
        assert!(shuffled(0, None).is_empty());
    }
}
