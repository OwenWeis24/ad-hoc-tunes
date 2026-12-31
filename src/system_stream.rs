//! Sends what the computer plays to a Sonos group.

use std::fmt;
use std::net::SocketAddrV4;
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::audio::Frame;
use crate::capture::{self, Capture};
use crate::cast::{Cast, Failure, Resource, Timeline, Timing};
use crate::domain::SampleRate;
use crate::stream::{Delivery, Kind, LiveSource, TransportState, WAV_HEADER_BYTES, longest_wav};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    PauseOrResume,
    Status,
    Quit,
}

#[derive(Debug)]
pub enum Notice {
    /// The output whose sound is being sent, at the start and when it changes.
    Output(String),
    /// The speaker reports that it is playing our audio.
    Playing,
    /// How far the speaker is behind the computer, once that is measured and
    /// again when it changes.
    Delay(Duration),
    Paused,
    /// The speaker stopped by itself or was stopped. It can be started again.
    Stopped(Failure),
    Status(Status),
}

#[derive(Clone, Copy, Debug)]
pub struct Status {
    pub streaming: bool,
    /// The computer has played something since the last status.
    pub heard: bool,
    /// Audio this stream lost because the speaker or the network was too slow.
    pub lost: Duration,
}

#[derive(Debug)]
pub enum Error {
    Capture(capture::Error),
    Speaker(Failure),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Capture(error) => error.fmt(f),
            Self::Speaker(failure) => failure.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

/// Where the sound goes and how.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub coordinator: SocketAddrV4,
    pub port: u16,
    pub rate: SampleRate,
    /// Audio kept in hand against network hesitation. It adds to the delay.
    pub buffer: Duration,
    pub timing: Timing,
}

/// A change of the delay that the eye does not notice.
const SAME_DELAY: Duration = Duration::from_millis(60);

/// Streams until told to quit. Once `input` is closed, a speaker that stops ends it.
pub fn stream_system(
    service: &Path,
    target: Target,
    input: &Receiver<Input>,
    mut notify: impl FnMut(Notice),
) -> Result<(), Error> {
    let ring = LiveSource::ring_frames(target.rate, target.buffer);
    let ring = NonZeroUsize::new(ring).unwrap_or(NonZeroUsize::MIN);
    let (capture, reader) = Capture::start(service, target.rate, ring).map_err(Error::Capture)?;
    let source = Arc::new(LiveSource::new(reader, target.rate, target.buffer));

    let start = || start(target, &source);
    let dropped = || source.late() + time(capture.dropped(), target.rate);
    let mut output = String::new();
    let mut cast = Some(start().map_err(Error::Speaker)?);
    // What the user was last told about this stream.
    let mut playing = false;
    // Paused in the Sonos app, so the speaker still holds this stream.
    let mut held = false;
    // Audio is also dropped, harmlessly, whenever nothing is streaming.
    let mut dropped_before = Duration::ZERO;
    let mut ever_played = false;
    let mut controlled = true;
    let mut next_poll = Instant::now();
    let mut told_delay: Option<Duration> = None;
    loop {
        let probe = cast.as_mut().and_then(Cast::next_probe);
        let probe = probe.filter(|probe| playing && *probe < next_poll);
        let due = probe.unwrap_or(next_poll);
        let wait = due.saturating_duration_since(Instant::now());
        let mut result = Ok(());
        match input.recv_timeout(wait) {
            Ok(Input::Quit) => return Ok(()),
            Ok(Input::Status) => {
                notify(Notice::Status(Status {
                    streaming: playing,
                    heard: source.take_heard(),
                    lost: if playing {
                        dropped().saturating_sub(dropped_before)
                    } else {
                        Duration::ZERO
                    },
                }));
                continue;
            }
            Ok(Input::PauseOrResume) => {
                playing = false;
                // Dropping the old stream also frees its port.
                if cast.take().is_some() && !held {
                    notify(Notice::Paused);
                } else {
                    result = start().map(|started| cast = Some(started));
                }
                held = false;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                controlled = false;
                thread::sleep(wait);
            }
        }
        if !playing {
            told_delay = None;
        } else if let Some(live) = &mut cast {
            if probe.is_some_and(|probe| probe <= Instant::now()) {
                live.probe();
            }
            let timeline = live.timeline().filter(Timeline::is_settled);
            if let Some(delay) = timeline.and_then(|line| source.delay(line.zero))
                && told_delay.is_none_or(|told| told.abs_diff(delay) > SAME_DELAY)
            {
                told_delay = Some(delay);
                notify(Notice::Delay(delay));
            }
            if probe.is_some() && result.is_ok() {
                continue;
            }
        }
        if let Some(error) = capture.failure() {
            return Err(Error::Capture(error));
        }
        let current = capture.output();
        if current != output {
            output.clone_from(&current);
            notify(Notice::Output(current));
        }

        if result.is_ok()
            && let Some(live) = &mut cast
        {
            match live.poll() {
                Ok(progress) if progress.finished => {
                    // The WAV is full, after hours.
                    cast = None;
                    result = start().map(|started| cast = Some(started));
                }
                Ok(progress) if progress.state == Some(TransportState::Paused) => {
                    if !std::mem::replace(&mut held, true) {
                        playing = false;
                        notify(Notice::Paused);
                    }
                }
                Ok(progress) if progress.delivery == Delivery::FlowingAndReportedPlaying => {
                    if std::mem::take(&mut held) {
                        // Resumed in the Sonos app. What it still holds is old.
                        cast = None;
                        result = start().map(|started| cast = Some(started));
                    } else if !playing {
                        playing = true;
                        ever_played = true;
                        dropped_before = dropped();
                        notify(Notice::Playing);
                    }
                }
                Ok(_) => {}
                Err(failure) => result = Err(failure),
            }
        }
        match result {
            Ok(()) => {}
            Err(failure) if ever_played && controlled && !matches!(failure, Failure::Replaced) => {
                cast = None;
                (playing, held) = (false, false);
                notify(Notice::Stopped(failure));
            }
            Err(failure) => return Err(Error::Speaker(failure)),
        }
        if cast.is_none() && !controlled {
            return Ok(());
        }
        let starting = !held && cast.as_ref().is_some_and(Cast::is_starting);
        let pause = target.timing.poll / if starting { 4 } else { 1 };
        next_poll = Instant::now() + pause;
    }
}

fn start(target: Target, source: &Arc<LiveSource>) -> Result<Cast, Failure> {
    let source = Arc::clone(source);
    let resource = Resource {
        kind: Kind::Live,
        bytes: WAV_HEADER_BYTES as u64 + longest_wav() * Frame::S16LE_BYTES as u64,
        duration: time(longest_wav(), target.rate),
        body: Box::new(move |_, out| source.write(out)),
    };
    Cast::start(target.coordinator, target.port, resource, target.timing)
}

fn time(frames: u64, rate: SampleRate) -> Duration {
    Duration::from_secs_f64(frames as f64 / f64::from(rate.hz()))
}
