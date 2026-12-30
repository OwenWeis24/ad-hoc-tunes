//! Plays on this computer, through PipeWire or PulseAudio.
//!
//! One thread answers the service's requests for audio by asking the feed for
//! more. The service holds a short buffer, so the feed may read from a disk.

use std::collections::VecDeque;
use std::ffi::CString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use pulseaudio::protocol::{self, Command, ProtocolError};

use crate::audio::Frame;
use crate::domain::SampleRate;
use crate::pulse::{COMMANDS, Connection, Done, FRAME_BYTES, OWN_OUTPUT, Writer, sample_spec};

pub use crate::pulse::{Error, service};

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

/// Every output that the sound service offers.
pub fn sinks(service: &Path) -> Result<Vec<Sink>, Error> {
    let mut connection = Connection::open(service, &Arc::default())?;
    let server: protocol::ServerInfo = connection.ask(&Command::GetServerInfo)?;
    let sinks: protocol::SinkInfoList = connection.ask(&Command::GetSinkInfoList)?;
    let clean = |text: &CString| text.to_string_lossy().replace(char::is_control, " ");
    Ok(sinks
        .iter()
        // Nobody would hear anything there.
        .filter(|sink| sink.name.to_bytes() != OWN_OUTPUT.as_bytes())
        .map(|sink| Sink {
            is_default: server.default_sink_name.as_ref() == Some(&sink.name),
            name: clean(&sink.name),
            description: clean(sink.description.as_ref().unwrap_or(&sink.name)),
        })
        .collect())
}

/// Makes an output the default one, for every program.
pub fn set_default(service: &Path, sink: &str) -> Result<(), Error> {
    let mut connection = Connection::open(service, &Arc::default())?;
    let name = CString::new(sink)
        .map_err(|_| ProtocolError::Invalid("not the name of an output".into()))?;
    let Done = connection.ask(&Command::SetDefaultSink(name))?;
    Ok(())
}

/// The volume of the default output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

/// Changes the volume of the default output by some percent, never above 100,
/// and returns what it is then. 0 only looks. Turning it up ends a mute.
pub fn change_volume(service: &Path, by: i32) -> Result<Volume, Error> {
    let mut connection = Connection::open(service, &Arc::default())?;
    let server: protocol::ServerInfo = connection.ask(&Command::GetServerInfo)?;
    let name = server.default_sink_name;
    let sink: protocol::SinkInfo =
        connection.ask(&Command::GetSinkInfo(protocol::GetSinkInfo {
            index: None,
            name: name.clone(),
        }))?;
    let full = protocol::Volume::NORM.as_u32();
    let channels = sink.cvolume.channels();
    let loudest = channels.iter().map(protocol::Volume::as_u32).max();
    let loudest = loudest.unwrap_or(full);
    let before = (u64::from(loudest) * 100 + u64::from(full) / 2) / u64::from(full);
    let before = i32::try_from(before).unwrap_or(100);
    let mut muted = sink.muted;
    if by == 0 {
        let percent = u8::try_from(before).unwrap_or(u8::MAX);
        return Ok(Volume { percent, muted });
    }
    // One that is above 100 already is not turned down by turning it up.
    let after = (before + by).clamp(0, before.max(100));
    let mut volume = protocol::ChannelVolume::empty();
    for channel in channels {
        // Left and right keep their balance, unless it is lost in silence.
        let share = match loudest {
            0 => 1.0,
            _ => f64::from(channel.as_u32()) / f64::from(loudest),
        };
        let raw = f64::from(full) * f64::from(after) / 100.0 * share;
        volume.push(protocol::Volume::from_u32_clamped(raw.round() as u32));
    }
    let Done = connection.ask(&Command::SetSinkVolume(protocol::SetDeviceVolumeParams {
        device_index: None,
        device_name: name.clone(),
        volume,
    }))?;
    if muted && by > 0 {
        let Done = connection.ask(&Command::SetSinkMute(protocol::SetDeviceMuteParams {
            device_index: None,
            device_name: name,
            mute: false,
        }))?;
        muted = false;
    }
    let percent = u8::try_from(after).unwrap_or(u8::MAX);
    Ok(Volume { percent, muted })
}

/// Audio being played. Dropping it silences it at once.
pub struct Output {
    shared: Arc<Shared>,
    writer: Writer,
    stream: u32,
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
    /// The number of the request for the time that is not answered yet.
    asked: Mutex<Option<u32>>,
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
        service: &Path,
        sink: Option<&str>,
        rate: SampleRate,
        volume: u8,
        feed: Box<Feed>,
    ) -> Result<Self, Error> {
        let stop = Arc::default();
        let mut connection = Connection::open(service, &stop)?;
        // Without a name, the service moves the sound along when the user makes
        // another output the default one.
        let name = sink
            .map(CString::new)
            .transpose()
            .map_err(|_| ProtocolError::Invalid("not the name of an output".into()))?;
        let bytes = (BUFFER.as_millis() as u32 * rate.hz() / 1000) * FRAME_BYTES as u32;
        let mut props = protocol::Props::new();
        props.set(protocol::Prop::MediaName, c"Music");
        props.set(protocol::Prop::MediaRole, c"music");
        let reply: protocol::CreatePlaybackStreamReply = connection.ask(
            &Command::CreatePlaybackStream(protocol::PlaybackStreamParams {
                sample_spec: sample_spec(rate.hz()),
                channel_map: protocol::ChannelMap::stereo(),
                sink_name: name,
                buffer_attr: protocol::stream::BufferAttr {
                    max_length: u32::MAX,
                    target_length: bytes,
                    pre_buffering: u32::MAX,
                    minimum_request_length: u32::MAX,
                    ..Default::default()
                },
                flags: protocol::stream::StreamFlags {
                    adjust_latency: true,
                    ..Default::default()
                },
                props,
                ..Default::default()
            }),
        )?;
        connection.wait_forever();

        let shared = Arc::new(Shared {
            stop,
            finished: AtomicBool::new(false),
            failure: Mutex::default(),
            volume: AtomicU8::new(volume.min(FULL_VOLUME)),
            clock: Mutex::new(Clock {
                heard: 0.0,
                at: Instant::now(),
                running: false,
            }),
            asked: Mutex::default(),
            sent: Mutex::default(),
            next: Mutex::default(),
            joined: Mutex::default(),
        });
        let writer = connection.writer();
        let thread = thread::spawn({
            let shared = Arc::clone(&shared);
            let engine = Engine {
                connection,
                stream: reply.channel,
                rate,
                wanted: reply.requested_bytes as usize,
                gain: gain(volume),
            };
            move || {
                if let Err(error) = engine.run(feed, &shared) {
                    *lock(&shared.failure) = Some(error.into());
                }
            }
        });
        Ok(Self {
            shared,
            writer,
            stream: reply.channel,
            rate,
            base: 0,
            paused: false,
            thread: Some(thread),
        })
    }

    pub fn set_paused(&mut self, paused: bool) -> Result<(), Error> {
        let params = protocol::stream::CorkStreamParams {
            channel: self.stream,
            cork: paused,
        };
        self.writer.send(&Command::CorkPlaybackStream(params))?;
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
                return Err(error.unwrap_or_else(|| {
                    ProtocolError::Invalid("playback ended unexpectedly".into()).into()
                }));
            }
            // Held while sending, so that the answer cannot come first.
            let mut asked = lock(&self.shared.asked);
            if asked.is_none() {
                let params = protocol::LatencyParams {
                    channel: self.stream,
                    now: SystemTime::now(),
                };
                match self.writer.send(&Command::GetPlaybackLatency(params)) {
                    Ok(number) => *asked = Some(number),
                    // A service that has just gone away also ends the thread,
                    // which knows more.
                    Err(_) if !self.shared.stop.load(Ordering::Relaxed) => {}
                    Err(error) => return Err(error.into()),
                }
            }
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
        let _ = self
            .writer
            .send(&Command::DeletePlaybackStream(self.stream));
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

struct Engine {
    connection: Connection,
    stream: u32,
    rate: SampleRate,
    /// Bytes that the service has room for.
    wanted: usize,
    gain: f32,
}

impl Engine {
    fn run(mut self, mut feed: Box<Feed>, shared: &Shared) -> Result<(), ProtocolError> {
        let writer = self.connection.writer();
        let mut frames = Vec::new();
        let mut message = Vec::new();
        let mut draining = None;
        loop {
            while draining.is_none() && self.wanted >= FRAME_BYTES {
                if shared.stop.load(Ordering::Acquire) {
                    return Ok(());
                }
                if frames.is_empty() && !feed(&mut frames) {
                    let next = lock(&shared.next).take();
                    if let Some(next) = next {
                        feed = next;
                        *lock(&shared.joined) = Some(lock(&shared.sent).total);
                        continue;
                    }
                    let command = Command::DrainPlaybackStream(self.stream);
                    draining = Some(writer.send(&command)?);
                    break;
                }
                let count = frames.len().min(self.wanted / FRAME_BYTES).min(BLOCK);
                let mut block: Vec<Frame> = frames.drain(..count).collect();
                self.keep(&block, shared);
                self.fade(&mut block, gain(shared.volume.load(Ordering::Relaxed)));
                writer.audio(self.stream, &block)?;
                self.wanted -= count * FRAME_BYTES;
            }

            if self.connection.receive(&mut message)? != COMMANDS {
                continue;
            }
            match self.connection.command(&message) {
                Some((_, Command::Request(request))) if request.channel == self.stream => {
                    self.wanted += request.length as usize;
                }
                Some((number, Command::Reply)) if draining == Some(number) => {
                    shared.finished.store(true, Ordering::Release);
                    return Ok(());
                }
                Some((number, Command::Reply)) => {
                    let mut asked = lock(&shared.asked);
                    if *asked == Some(number) {
                        *asked = None;
                        drop(asked);
                        self.set_clock(&self.connection.reply(&message)?, shared);
                    }
                }
                Some((_, Command::Error(error))) => return Err(ProtocolError::ServerError(error)),
                Some((_, Command::PlaybackStreamKilled(_))) => {
                    return Err(ProtocolError::ServerError(protocol::PulseError::Killed));
                }
                _ => {}
            }
        }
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

    fn set_clock(&self, latency: &protocol::PlaybackLatency, shared: &Shared) {
        let bytes_per_second = f64::from(self.rate.hz()) * FRAME_BYTES as f64;
        let taken = latency.read_offset.max(0) as f64 / bytes_per_second;
        let heard = taken - latency.sink_usec as f64 / 1e6;
        let mut clock = lock(&shared.clock);
        // Estimates vary a little; a position that goes back would look wrong.
        clock.heard = clock.heard.max(heard);
        clock.at = Instant::now();
        clock.running = latency.playing;
    }
}
