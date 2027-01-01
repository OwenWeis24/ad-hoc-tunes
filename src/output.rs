//! Plays on this computer. What is the same on every system is here; `pulse` holds
//! what talks to the sound service of Linux, and `polled` to those of Windows and macOS.
//!
//! One thread fills the service's short buffer by asking the feed for more. The
//! buffer lasts long enough for the feed to read from a disk.

#[cfg(all(unix, not(target_os = "macos")))]
#[path = "output/pulse.rs"]
mod system;
#[cfg(any(windows, target_os = "macos"))]
#[path = "output/polled.rs"]
mod system;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::audio::Frame;
use crate::domain::SampleRate;

pub use system::{Error, Service, VOLUME_REACHES_SPEAKERS, change_volume, service, sinks};

/// How much audio the service holds. A change of volume is heard this much later.
const BUFFER: Duration = Duration::from_millis(250);
/// The most audio sent in one message.
const BLOCK: usize = 4096;
/// How fast the volume follows a change, per frame; without this it would click.
const GLIDE: f32 = 0.002;
/// How much of the audio already sent is kept for `heard`, in seconds.
const KEPT: usize = 2;

pub const FULL_VOLUME: u8 = 100;

/// Appends the next frames. Returns false, and appends nothing, at the end.
pub type Feed = dyn FnMut(&mut Vec<Frame>) -> bool + Send;

/// An output of this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sink {
    pub name: String,
    pub description: String,
    pub is_default: bool,
}

/// The volume of an output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

/// Audio being played. Dropping it silences it at once.
pub struct Output {
    shared: Arc<Shared>,
    remote: system::Remote,
    rate: SampleRate,
    /// How many frames were sent before the current track.
    base: u64,
    paused: bool,
    thread: Option<JoinHandle<()>>,
}

struct Shared {
    stop: Arc<AtomicBool>,
    finished: AtomicBool,
    failure: Mutex<Option<Error>>,
    volume: AtomicU8,
    clock: Mutex<Clock>,
    sent: Mutex<Sent>,
    /// What follows without a gap.
    next: Mutex<Option<Box<Feed>>>,
    /// How many frames had been sent when `next` took over.
    joined: Mutex<Option<u64>>,
}

/// What the service last said about the time.
struct Clock {
    /// Seconds of audio that have been heard.
    heard: f64,
    at: Instant,
    running: bool,
}

/// The latest audio sent, and how many frames were sent in all.
#[derive(Default)]
struct Sent {
    frames: VecDeque<Frame>,
    total: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub position: Duration,
    /// Sound is really coming out.
    pub running: bool,
    pub paused: bool,
    /// The whole track has been heard.
    pub finished: bool,
}

impl Output {
    /// Plays on the named output, or on the default one. The volume is a
    /// percentage and never amplifies.
    pub fn start(
        service: &Service,
        sink: Option<&str>,
        rate: SampleRate,
        volume: u8,
        feed: Box<Feed>,
    ) -> Result<Self, Error> {
        let shared = Arc::new(Shared {
            stop: Arc::default(),
            finished: AtomicBool::new(false),
            failure: Mutex::default(),
            volume: AtomicU8::new(volume.min(FULL_VOLUME)),
            clock: Mutex::new(Clock {
                heard: 0.0,
                at: Instant::now(),
                running: false,
            }),
            sent: Mutex::default(),
            next: Mutex::default(),
            joined: Mutex::default(),
        });
        let mix = Mix {
            feed,
            frames: Vec::new(),
            rate,
            gain: gain(volume),
        };
        let (remote, thread) = system::start(service, sink, mix, &shared)?;
        Ok(Self {
            shared,
            remote,
            rate,
            base: 0,
            paused: false,
            thread: Some(thread),
        })
    }

    pub fn set_paused(&mut self, paused: bool) -> Result<(), Error> {
        self.remote.set_paused(paused)?;
        self.paused = paused;
        let mut clock = lock(&self.shared.clock);
        clock.heard = clock.now(self.rate, &self.shared.sent);
        clock.at = Instant::now();
        clock.running = false;
        Ok(())
    }

    pub fn set_volume(&self, volume: u8) {
        let volume = volume.min(FULL_VOLUME);
        self.shared.volume.store(volume, Ordering::Relaxed);
    }

    /// Lets another track of the same rate follow this one without a gap. Only
    /// one can wait at a time.
    pub fn follow_with(&self, feed: Box<Feed>) {
        *lock(&self.shared.next) = Some(feed);
    }

    /// Takes that back, unless its first samples were sent already.
    pub fn follow_with_nothing(&self) {
        *lock(&self.shared.next) = None;
    }

    /// Whether the track that follows has taken over. If so, `progress` is
    /// about that track from now on.
    pub fn advance(&mut self) -> bool {
        let joined = lock(&self.shared.joined).take();
        if let Some(joined) = joined {
            self.base = joined;
        }
        joined.is_some()
    }

    /// How far it is, and why it failed if it did. Asks the service for the
    /// time, so the answer improves with regular calls.
    pub fn progress(&mut self) -> Result<Progress, Error> {
        if let Some(error) = lock(&self.shared.failure).take() {
            return Err(error);
        }
        let finished = self.shared.finished.load(Ordering::Acquire);
        if !finished {
            if self.thread.as_ref().is_none_or(JoinHandle::is_finished)
                && !self.shared.finished.load(Ordering::Acquire)
            {
                // The failure can have been stored since the first look.
                let error = lock(&self.shared.failure).take();
                return Err(error.unwrap_or_else(system::ended_early));
            }
            self.remote.look();
        }
        let clock = lock(&self.shared.clock);
        let mut position = clock.now(self.rate, &self.shared.sent);
        let hz = f64::from(self.rate.hz());
        let mut finished = finished;
        if let Some(joined) = *lock(&self.shared.joined) {
            let end = joined as f64 / hz;
            finished |= position >= end;
            position = position.min(end);
        }
        let position = (position - self.base as f64 / hz).max(0.0);
        Ok(Progress {
            position: Duration::from_secs_f64(position),
            running: clock.running && !self.paused,
            paused: self.paused,
            finished,
        })
    }

    /// Fills `out` with what is being heard now, before the volume. Returns
    /// false if that is not known.
    pub fn heard(&self, out: &mut [Frame]) -> bool {
        let clock = lock(&self.shared.clock);
        if !clock.running {
            return false;
        }
        let end = clock.now(self.rate, &self.shared.sent) * f64::from(self.rate.hz());
        drop(clock);
        let sent = lock(&self.shared.sent);
        let first_kept = sent.total - sent.frames.len() as u64;
        let Some(start) = (end as u64)
            .checked_sub(out.len() as u64)
            .and_then(|start| start.checked_sub(first_kept))
        else {
            return false;
        };
        let frames = sent.frames.iter().skip(start as usize);
        let mut count = 0;
        for (out, frame) in out.iter_mut().zip(frames) {
            *out = *frame;
            count += 1;
        }
        count == out.len()
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        // The thread sees the flag within a moment, but silence should not wait.
        self.remote.end();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Clock {
    /// Seconds heard by now: never more than was sent.
    fn now(&self, rate: SampleRate, sent: &Mutex<Sent>) -> f64 {
        if !self.running {
            return self.heard;
        }
        let limit = lock(sent).total as f64 / f64::from(rate.hz());
        (self.heard + self.at.elapsed().as_secs_f64())
            .min(limit)
            .max(self.heard)
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Half on the scale sounds about half as loud.
fn gain(volume: u8) -> f32 {
    let share = f32::from(volume.min(FULL_VOLUME)) / f32::from(FULL_VOLUME);
    share.powi(3)
}

/// The audio on its way to the service: what the feeds give, one after the other, at
/// the chosen volume.
struct Mix {
    feed: Box<Feed>,
    frames: Vec<Frame>,
    rate: SampleRate,
    gain: f32,
}

impl Mix {
    /// The next frames, at most `BLOCK` or `most`. `None` when nothing follows.
    fn next(&mut self, most: usize, shared: &Shared) -> Option<Vec<Frame>> {
        while self.frames.is_empty() && !(self.feed)(&mut self.frames) {
            self.feed = lock(&shared.next).take()?;
            *lock(&shared.joined) = Some(lock(&shared.sent).total);
        }
        let count = self.frames.len().min(most).min(BLOCK);
        let mut block: Vec<Frame> = self.frames.drain(..count).collect();
        self.keep(&block, shared);
        self.fade(&mut block, gain(shared.volume.load(Ordering::Relaxed)));
        Some(block)
    }

    fn keep(&self, block: &[Frame], shared: &Shared) {
        let mut sent = lock(&shared.sent);
        sent.frames.extend(block);
        sent.total += block.len() as u64;
        let extra = sent
            .frames
            .len()
            .saturating_sub(KEPT * self.rate.hz() as usize);
        sent.frames.drain(..extra);
    }

    /// Full volume leaves every sample as it is.
    fn fade(&mut self, block: &mut [Frame], target: f32) {
        for frame in block {
            if self.gain != target {
                self.gain += (target - self.gain) * GLIDE;
                if (target - self.gain).abs() < 0.0005 {
                    self.gain = target;
                }
            }
            if self.gain != 1.0 {
                frame.left *= self.gain;
                frame.right *= self.gain;
            }
        }
    }
}
