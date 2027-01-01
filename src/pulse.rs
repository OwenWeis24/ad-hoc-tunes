//! A connection to PipeWire or PulseAudio. Both speak PulseAudio's protocol on a
//! local socket; `capture` records through it and `output` plays through it.

use std::ffi::CStr;
use std::fmt;
use std::io::{self, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use pulseaudio::protocol::{self, Command, ProtocolError};

use crate::audio::Frame;

/// The channel that carries commands instead of audio.
pub const COMMANDS: u32 = u32::MAX;
/// Audio travels as two 32-bit floating point samples per frame.
pub const FRAME_BYTES: usize = 8;
/// The output that `detour` makes. Always the same name, because sound services
/// remember every name they have seen.
pub const OWN_OUTPUT: &str = "ad-hoc-tunes";
/// What earlier versions called it. They may have left one behind.
pub const OLD_OUTPUT: &str = "ad-hoc-tunes-sonos";

/// Whether this output is one that `detour` made.
pub fn is_own(output: &CStr) -> bool {
    [OWN_OUTPUT, OLD_OUTPUT]
        .iter()
        .any(|own| own.as_bytes() == output.to_bytes())
}

/// How often a waiting read looks at the stop flag.
const TICK: Duration = Duration::from_millis(100);
const REPLY_TIMEOUT: Duration = Duration::from_secs(3);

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

/// The socket of a sound service.
pub type Service = PathBuf;

/// That of this login session.
pub fn service() -> Result<Service, Error> {
    pulseaudio::socket_path_from_env().ok_or(Error::NoService)
}

/// The stereo float format of every stream here.
pub fn sample_spec(rate: u32) -> protocol::SampleSpec {
    protocol::SampleSpec {
        format: protocol::SampleFormat::Float32Le,
        channels: 2,
        sample_rate: rate,
    }
}

/// The reply to a command that only succeeds or fails.
pub struct Done;

impl protocol::TagStructRead for Done {
    fn read(_: &mut protocol::TagStructReader<'_>, _: u16) -> Result<Self, ProtocolError> {
        Ok(Self)
    }
}

// Only the service writes it, but the trait asks for both directions.
impl protocol::TagStructWrite for Done {
    fn write(&self, _: &mut protocol::TagStructWriter<'_>, _: u16) -> Result<(), ProtocolError> {
        Ok(())
    }
}

impl protocol::CommandReply for Done {}

/// The reply to `LoadModule`.
pub struct ModuleIndex(pub u32);

impl protocol::TagStructRead for ModuleIndex {
    fn read(reader: &mut protocol::TagStructReader<'_>, _: u16) -> Result<Self, ProtocolError> {
        reader.read_u32().map(Self)
    }
}

// Only the service writes it, but the trait asks for both directions.
impl protocol::TagStructWrite for ModuleIndex {
    fn write(
        &self,
        writer: &mut protocol::TagStructWriter<'_>,
        _: u16,
    ) -> Result<(), ProtocolError> {
        writer.write_u32(self.0)
    }
}

impl protocol::CommandReply for ModuleIndex {}

pub struct Connection {
    socket: BufReader<Patient>,
    writer: Writer,
    version: u16,
}

impl Connection {
    /// Connects and introduces this program. Every read gives up once `stop` is
    /// set, and until `wait_forever` also when an answer takes too long.
    pub fn open(service: &Path, stop: &Arc<AtomicBool>) -> Result<Self, Error> {
        let socket = UnixStream::connect(service)?;
        socket.set_read_timeout(Some(TICK))?;
        socket.set_write_timeout(Some(REPLY_TIMEOUT))?;
        let writer = Writer(Arc::new(Mutex::new(Outgoing {
            socket: socket.try_clone()?,
            version: protocol::MAX_VERSION,
            sequence: 0,
        })));
        let mut this = Self {
            socket: BufReader::new(Patient {
                socket,
                stop: Arc::clone(stop),
                deadline: Some(Instant::now() + REPLY_TIMEOUT),
            }),
            writer,
            version: protocol::MAX_VERSION,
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
        this.writer.lock().version = this.version;
        let mut names = protocol::Props::new();
        names.set(protocol::Prop::ApplicationName, c"ad-hoc-tunes");
        let _: protocol::SetClientNameReply = this.ask(&Command::SetClientName(names))?;
        Ok(this)
    }

    /// For the part after the setup, in which silence is normal.
    pub fn wait_forever(&mut self) {
        self.socket.get_mut().deadline = None;
    }

    pub fn writer(&self) -> Writer {
        self.writer.clone()
    }

    pub fn send(&self, command: &Command) -> Result<u32, ProtocolError> {
        self.writer.send(command)
    }

    /// Sends a command and waits for its reply, ignoring everything else.
    pub fn ask<T: protocol::CommandReply>(
        &mut self,
        command: &Command,
    ) -> Result<T, ProtocolError> {
        let sequence = self.send(command)?;
        // Every answer has its own time, however long the connection lasts.
        if let Some(deadline) = &mut self.socket.get_mut().deadline {
            *deadline = Instant::now() + REPLY_TIMEOUT;
        }
        let mut message = Vec::new();
        loop {
            self.receive(&mut message)?;
            match self.command(&message) {
                Some((number, Command::Error(error))) if number == sequence => {
                    return Err(ProtocolError::ServerError(error));
                }
                Some((number, Command::Reply)) if number == sequence => {
                    return self.reply(&message);
                }
                _ => {}
            }
        }
    }

    /// Reads one message with its header and returns its channel.
    pub fn receive(&mut self, message: &mut Vec<u8>) -> Result<u32, ProtocolError> {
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

    /// The command in a received message and its number. An unknown command is
    /// not our concern: its length was still valid.
    pub fn command(&self, message: &[u8]) -> Option<(u32, Command)> {
        protocol::read_command_message(&mut &message[..], self.version).ok()
    }

    pub fn reply<T: protocol::CommandReply>(&self, message: &[u8]) -> Result<T, ProtocolError> {
        Ok(protocol::read_reply_message(&mut &message[..], self.version)?.1)
    }
}

/// The sending half, which any thread may use. Messages are never mixed up.
#[derive(Clone)]
pub struct Writer(Arc<Mutex<Outgoing>>);

struct Outgoing {
    socket: UnixStream,
    version: u16,
    sequence: u32,
}

impl Writer {
    fn lock(&self) -> MutexGuard<'_, Outgoing> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns the number that the reply will carry.
    pub fn send(&self, command: &Command) -> Result<u32, ProtocolError> {
        let mut this = self.lock();
        this.sequence = this.sequence.wrapping_add(1);
        let (sequence, version) = (this.sequence, this.version);
        protocol::write_command_message(&mut this.socket, sequence, command, version)?;
        Ok(sequence)
    }

    pub fn audio(&self, channel: u32, frames: &[Frame]) -> Result<(), ProtocolError> {
        let mut message = Vec::with_capacity(protocol::DESCRIPTOR_SIZE + frames.len() * 8);
        let head = protocol::Descriptor {
            length: (frames.len() * FRAME_BYTES) as u32,
            channel,
            offset: 0,
            flags: protocol::DescriptorFlags::empty(),
        };
        protocol::write_descriptor(&mut message, &head)?;
        for frame in frames {
            message.extend(frame.left.to_le_bytes());
            message.extend(frame.right.to_le_bytes());
        }
        self.lock().socket.write_all(&message)?;
        Ok(())
    }
}

/// A socket whose reads wait, but give up on shutdown or at the deadline.
struct Patient {
    socket: UnixStream,
    stop: Arc<AtomicBool>,
    deadline: Option<Instant>,
}

impl Read for Patient {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.stop.load(Ordering::Acquire) {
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
