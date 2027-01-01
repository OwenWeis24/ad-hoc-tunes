//! Plays through PipeWire or PulseAudio, which ask for audio when they need more.

use std::ffi::CString;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime};

use pulseaudio::protocol::{self, Command, ProtocolError};

use super::{BUFFER, Mix, Shared, Sink, Volume, lock};
use crate::pulse::{COMMANDS, Connection, Done, FRAME_BYTES, Writer, is_own, sample_spec};

pub use crate::pulse::{Error, Service, service};

/// What is recorded for a speaker has the volume of the computer.
pub const VOLUME_REACHES_SPEAKERS: bool = true;

/// Every output that the sound service offers.
pub fn sinks(service: &Service) -> Result<Vec<Sink>, Error> {
    let mut connection = Connection::open(service, &Arc::default())?;
    let server: protocol::ServerInfo = connection.ask(&Command::GetServerInfo)?;
    let sinks: protocol::SinkInfoList = connection.ask(&Command::GetSinkInfoList)?;
    let clean = |text: &CString| text.to_string_lossy().replace(char::is_control, " ");
    Ok(sinks
        .iter()
        // That one leads to the others, and cannot lead to itself.
        .filter(|sink| !is_own(&sink.name))
        .map(|sink| Sink {
            is_default: server.default_sink_name.as_ref() == Some(&sink.name),
            name: clean(&sink.name),
            description: clean(sink.description.as_ref().unwrap_or(&sink.name)),
        })
        .collect())
}

/// Changes the volume of the named output, or of the default one, by some percent,
/// never above 100, and returns what it is then. 0 only looks. Turning it up ends
/// a mute.
pub fn change_volume(service: &Service, sink: Option<&str>, by: i32) -> Result<Volume, Error> {
    let mut connection = Connection::open(service, &Arc::default())?;
    let name = match sink {
        Some(sink) => CString::new(sink).ok(),
        None => {
            let server: protocol::ServerInfo = connection.ask(&Command::GetServerInfo)?;
            server.default_sink_name
        }
    };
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

/// What controls the stream from outside its thread.
pub struct Remote {
    writer: Writer,
    stream: u32,
    asked: Arc<Asked>,
}

/// The number of the request for the time that is not answered yet.
type Asked = Mutex<Option<u32>>;

pub fn start(
    service: &Service,
    sink: Option<&str>,
    mix: Mix,
    shared: &Arc<Shared>,
) -> Result<(Remote, JoinHandle<()>), Error> {
    let rate = mix.rate;
    let mut connection = Connection::open(service, &shared.stop)?;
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

    let asked = Arc::<Asked>::default();
    let remote = Remote {
        writer: connection.writer(),
        stream: reply.channel,
        asked: Arc::clone(&asked),
    };
    let engine = Engine {
        connection,
        stream: reply.channel,
        wanted: reply.requested_bytes as usize,
        mix,
        asked,
    };
    let shared = Arc::clone(shared);
    let thread = thread::spawn(move || {
        if let Err(error) = engine.run(&shared) {
            *lock(&shared.failure) = Some(error.into());
        }
    });
    Ok((remote, thread))
}

pub fn ended_early() -> Error {
    ProtocolError::Invalid("playback ended unexpectedly".into()).into()
}

impl Remote {
    pub fn set_paused(&self, paused: bool) -> Result<(), Error> {
        let params = protocol::stream::CorkStreamParams {
            channel: self.stream,
            cork: paused,
        };
        self.writer.send(&Command::CorkPlaybackStream(params))?;
        Ok(())
    }

    /// Asks for the time, unless an answer is still on its way.
    pub fn look(&self) {
        // Held while sending, so that the answer cannot come first.
        let mut asked = lock(&self.asked);
        if asked.is_none() {
            let params = protocol::LatencyParams {
                channel: self.stream,
                now: SystemTime::now(),
            };
            // A service that has just gone away also ends the thread, which knows
            // more.
            *asked = self.writer.send(&Command::GetPlaybackLatency(params)).ok();
        }
    }

    pub fn end(&self) {
        let _ = self
            .writer
            .send(&Command::DeletePlaybackStream(self.stream));
    }
}

struct Engine {
    connection: Connection,
    stream: u32,
    /// Bytes that the service has room for.
    wanted: usize,
    mix: Mix,
    asked: Arc<Asked>,
}

impl Engine {
    fn run(mut self, shared: &Shared) -> Result<(), ProtocolError> {
        let writer = self.connection.writer();
        let mut message = Vec::new();
        let mut draining = None;
        loop {
            while draining.is_none() && self.wanted >= FRAME_BYTES {
                if shared.stop.load(Ordering::Acquire) {
                    return Ok(());
                }
                let Some(block) = self.mix.next(self.wanted / FRAME_BYTES, shared) else {
                    let command = Command::DrainPlaybackStream(self.stream);
                    draining = Some(writer.send(&command)?);
                    break;
                };
                writer.audio(self.stream, &block)?;
                self.wanted -= block.len() * FRAME_BYTES;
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
                    let mut asked = lock(&self.asked);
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

    fn set_clock(&self, latency: &protocol::PlaybackLatency, shared: &Shared) {
        let bytes_per_second = f64::from(self.mix.rate.hz()) * FRAME_BYTES as f64;
        let taken = latency.read_offset.max(0) as f64 / bytes_per_second;
        let heard = taken - latency.sink_usec as f64 / 1e6;
        let mut clock = lock(&shared.clock);
        // Estimates vary a little; a position that goes back would look wrong.
        clock.heard = clock.heard.max(heard);
        clock.at = Instant::now();
        clock.running = latency.playing;
    }
}
