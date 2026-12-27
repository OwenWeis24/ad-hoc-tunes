//! Records what the computer plays, from PipeWire or PulseAudio.
//!
//! Both speak PulseAudio's protocol on a local socket, and both offer a "monitor"
//! of every output. One thread reads it into the ring and never waits for the
//! other side: what does not fit is dropped and counted.

use std::ffi::{CStr, CString};
use std::fmt;
use std::io::{self, BufReader, Read};
use std::num::NonZeroUsize;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use pulseaudio::protocol::{self, Command, ProtocolError};

use crate::audio::{Frame, FrameReader, FrameWriter, frame_ring};
use crate::domain::SampleRate;

/// The monitor of whichever output is the default.
const SOURCE: &CStr = c"@DEFAULT_MONITOR@";
const COMMANDS: u32 = u32::MAX;
const FRAME_BYTES: usize = 8;
/// How much audio the server collects before it delivers it.
const FRAGMENT: Duration = Duration::from_millis(20);
/// How often a waiting read looks at the stop flag.
const TICK: Duration = Duration::from_millis(100);
const REPLY_TIMEOUT: Duration = Duration::from_secs(3);
/// How long the audio service may be away, for example while it restarts.
const PATIENCE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(250);

#[derive(Debug)]
pub enum Error {
    /// There is no sound service in this login session.
    NoService,
    Service(ProtocolError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoService => f.write_str(
                "no PipeWire or PulseAudio service found. Run this as the user who is \
                 logged in to the desktop, without sudo",
            ),
            Self::Service(error) => write!(f, "the sound service failed: {error}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<ProtocolError> for Error {
    fn from(error: ProtocolError) -> Self {
        Self::Service(error)
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Service(error.into())
    }
}

/// The socket of this session's sound service.
pub fn service() -> Result<PathBuf, Error> {
    pulseaudio::socket_path_from_env().ok_or(Error::NoService)
}

/// A running recording. Dropping it ends it.
pub struct Capture {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    dropped: AtomicU64,
    output: Mutex<String>,
    failure: Mutex<Option<Error>>,
}

impl Capture {
    /// Records the default output, and follows it when the user picks another.
    /// The service converts to `rate` and stereo.
    pub fn start(
        service: &Path,
        rate: SampleRate,
        capacity: NonZeroUsize,
    ) -> Result<(Self, FrameReader), Error> {
        let shared = Arc::new(Shared::default());
        let (writer, reader) = frame_ring(capacity);
        let recording = Recording::open(service, rate, &shared)?;
        let thread = thread::spawn({
            let (service, shared) = (service.to_owned(), Arc::clone(&shared));
            move || {
                if let Err(error) = record(recording, writer, &service, rate, &shared) {
                    *lock(&shared.failure) = Some(error);
                }
            }
        });
        let capture = Self {
            shared,
            thread: Some(thread),
        };
        Ok((capture, reader))
    }

    /// The name of the output that is being recorded.
    pub fn output(&self) -> String {
        lock(&self.shared.output).clone()
    }

    /// Why the recording ended, once.
    pub fn failure(&self) -> Option<Error> {
        lock(&self.shared.failure).take()
    }

    /// Frames that did not fit into the ring.
    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Records until told to stop, starting over when the default output changes or
/// the service goes away for a moment.
fn record(
    mut recording: Recording,
    mut writer: FrameWriter,
    service: &Path,
    rate: SampleRate,
    shared: &Arc<Shared>,
) -> Result<(), Error> {
    loop {
        let _ = recording.run(&mut writer, shared);
        let lost = Instant::now();
        recording = loop {
            if shared.stop.load(Ordering::Acquire) {
                return Ok(());
            }
            match Recording::open(service, rate, shared) {
                Ok(recording) => break recording,
                Err(error) if lost.elapsed() > PATIENCE => return Err(error),
                Err(_) => thread::sleep(RETRY),
            }
        };
    }
}

/// One connection with one record stream.
struct Recording {
    socket: BufReader<Patient>,
    version: u16,
    sequence: u32,
    stream: u32,
    output: Option<CString>,
}

impl Recording {
    fn open(service: &Path, rate: SampleRate, shared: &Arc<Shared>) -> Result<Self, Error> {
        let socket = UnixStream::connect(service)?;
        socket.set_read_timeout(Some(TICK))?;
        socket.set_write_timeout(Some(REPLY_TIMEOUT))?;
        let mut this = Self {
            socket: BufReader::new(Patient {
                socket,
                shared: Arc::clone(shared),
                deadline: Some(Instant::now() + REPLY_TIMEOUT),
            }),
            version: protocol::MAX_VERSION,
            sequence: 0,
            stream: 0,
            output: None,
        };
        let cookie = pulseaudio::cookie_path_from_env()
            .and_then(|path| std::fs::read(path).ok())
            .unwrap_or_default();
        let auth: protocol::AuthReply = this.ask(&Command::Auth(protocol::AuthParams {
            version: protocol::MAX_VERSION,
            supports_shm: false,
            supports_memfd: false,
            cookie,
        }))?;
        this.version = auth.version.min(protocol::MAX_VERSION);
        let mut names = protocol::Props::new();
        names.set(protocol::Prop::ApplicationName, c"ad-hoc-tunes");
        let _: protocol::SetClientNameReply = this.ask(&Command::SetClientName(names))?;

        // Asked for before the output is looked up, so that no change is missed.
        this.send(&Command::Subscribe(protocol::SubscriptionMask::SERVER))?;
        let server: protocol::ServerInfo = this.ask(&Command::GetServerInfo)?;
        this.output = server.default_sink_name;

        let bytes = FRAGMENT.as_millis() as u32 * rate.hz() / 1000 * FRAME_BYTES as u32;
        let stream: protocol::CreateRecordStreamReply =
            this.ask(&Command::CreateRecordStream(protocol::RecordStreamParams {
                sample_spec: protocol::SampleSpec {
                    format: protocol::SampleFormat::Float32Le,
                    channels: 2,
                    sample_rate: rate.hz(),
                },
                channel_map: protocol::ChannelMap::stereo(),
                source_name: Some(SOURCE.to_owned()),
                buffer_attr: protocol::stream::BufferAttr {
                    max_length: u32::MAX,
                    fragment_size: bytes,
                    ..Default::default()
                },
                flags: protocol::stream::StreamFlags {
                    adjust_latency: true,
                    ..Default::default()
                },
                ..Default::default()
            }))?;
        this.stream = stream.channel;
        // The default may have changed between the two requests.
        this.send(&Command::GetServerInfo)?;
        this.socket.get_mut().deadline = None;
        *lock(&shared.output) = this
            .output
            .as_deref()
            .map_or("unknown".into(), |name| name.to_string_lossy().into_owned());
        Ok(this)
    }

    fn send(&mut self, command: &Command) -> Result<u32, ProtocolError> {
        self.sequence += 1;
        let socket = &mut self.socket.get_mut().socket;
        protocol::write_command_message(socket, self.sequence, command, self.version)?;
        Ok(self.sequence)
    }

    /// Sends a command and waits for its reply, ignoring everything else.
    fn ask<T: protocol::CommandReply>(&mut self, command: &Command) -> Result<T, ProtocolError> {
        let sequence = self.send(command)?;
        let mut message = Vec::new();
        loop {
            self.receive(&mut message)?;
            match protocol::read_command_message(&mut &message[..], self.version) {
                Ok((number, Command::Error(error))) if number == sequence => {
                    return Err(ProtocolError::ServerError(error));
                }
                Ok((number, Command::Reply)) if number == sequence => {
                    return Ok(protocol::read_reply_message(&mut &message[..], self.version)?.1);
                }
                _ => {}
            }
        }
    }

    /// Reads one message with its header and returns its channel.
    fn receive(&mut self, message: &mut Vec<u8>) -> Result<u32, ProtocolError> {
        let head = protocol::read_descriptor(&mut self.socket)?;
        let length = head.length as usize;
        if length > protocol::MAX_MEMBLOCKQ_LENGTH {
            return Err(ProtocolError::Invalid("message too long".into()));
        }
        message.clear();
        protocol::write_descriptor(message, &head)?;
        message.resize(protocol::DESCRIPTOR_SIZE + length, 0);
        self.socket
            .read_exact(&mut message[protocol::DESCRIPTOR_SIZE..])?;
        Ok(head.channel)
    }

    /// Queues audio until the default output changes. Any other end is an error.
    fn run(&mut self, writer: &mut FrameWriter, shared: &Shared) -> Result<(), ProtocolError> {
        let mut message = Vec::new();
        let mut frames = Vec::new();
        loop {
            let channel = self.receive(&mut message)?;
            if channel == self.stream {
                // The service never splits a frame between messages.
                let (samples, _) = message[protocol::DESCRIPTOR_SIZE..].as_chunks();
                frames.clear();
                frames.extend(samples.iter().map(frame));
                let dropped = frames.len() - writer.write(&frames);
                shared.dropped.fetch_add(dropped as u64, Ordering::Relaxed);
                continue;
            }
            if channel != COMMANDS {
                continue;
            }
            // An unknown command is not our concern: its length was still valid.
            match protocol::read_command_message(&mut &message[..], self.version) {
                Ok((_, Command::SubscribeEvent(_))) => {
                    self.send(&Command::GetServerInfo)?;
                }
                Ok((_, Command::Reply)) => {
                    let reply = protocol::read_reply_message(&mut &message[..], self.version);
                    // The empty reply to `Subscribe` does not parse as this.
                    if let Ok((
                        _,
                        protocol::ServerInfo {
                            default_sink_name, ..
                        },
                    )) = reply
                        && default_sink_name != self.output
                    {
                        return Ok(());
                    }
                }
                Ok((_, Command::RecordStreamKilled(_))) => {
                    return Err(ProtocolError::ServerError(protocol::PulseError::Killed));
                }
                _ => {}
            }
        }
    }
}

fn frame(bytes: &[u8; FRAME_BYTES]) -> Frame {
    let [a, b, c, d, e, f, g, h] = *bytes;
    Frame {
        left: f32::from_le_bytes([a, b, c, d]),
        right: f32::from_le_bytes([e, f, g, h]),
    }
}

/// A socket whose reads wait, but give up on shutdown or at the deadline.
struct Patient {
    socket: UnixStream,
    shared: Arc<Shared>,
    deadline: Option<Instant>,
}

impl Read for Patient {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.shared.stop.load(Ordering::Acquire) {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            if self.deadline.is_some_and(|end| Instant::now() > end) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match self.socket.read(bytes) {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                result => return result,
            }
        }
    }
}
