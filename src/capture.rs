//! Records what the computer plays, from PipeWire or PulseAudio.
//!
//! Both speak PulseAudio's protocol on a local socket, and both offer a "monitor"
//! of every output. One thread reads it into the ring and never waits for the
//! other side: what does not fit is dropped and counted.

use std::ffi::{CStr, CString};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use pulseaudio::protocol::{self, Command, ProtocolError};

use crate::audio::{Frame, FrameReader, FrameWriter, frame_ring};
use crate::domain::SampleRate;
use crate::pulse::{COMMANDS, Connection, FRAME_BYTES, sample_spec};

pub use crate::pulse::{Error, service};

/// The monitor of whichever output is the default.
const SOURCE: &CStr = c"@DEFAULT_MONITOR@";
/// How much audio the server collects before it delivers it.
const FRAGMENT: Duration = Duration::from_millis(20);
/// How long the audio service may be away, for example while it restarts.
const PATIENCE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(250);

/// A running recording. Dropping it ends it.
pub struct Capture {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    stop: Arc<AtomicBool>,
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
    connection: Connection,
    stream: u32,
    output: Option<CString>,
}

impl Recording {
    fn open(service: &Path, rate: SampleRate, shared: &Shared) -> Result<Self, Error> {
        let mut connection = Connection::open(service, &shared.stop)?;

        // Asked for before the output is looked up, so that no change is missed.
        connection.send(&Command::Subscribe(protocol::SubscriptionMask::SERVER))?;
        let server: protocol::ServerInfo = connection.ask(&Command::GetServerInfo)?;
        let output = server.default_sink_name;

        let bytes = FRAGMENT.as_millis() as u32 * rate.hz() / 1000 * FRAME_BYTES as u32;
        let stream: protocol::CreateRecordStreamReply =
            connection.ask(&Command::CreateRecordStream(protocol::RecordStreamParams {
                sample_spec: sample_spec(rate.hz()),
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
        // The default may have changed between the two requests.
        connection.send(&Command::GetServerInfo)?;
        connection.wait_forever();
        *lock(&shared.output) = output
            .as_deref()
            .map_or("unknown".into(), |name| name.to_string_lossy().into_owned());
        Ok(Self {
            connection,
            stream: stream.channel,
            output,
        })
    }

    /// Queues audio until the default output changes. Any other end is an error.
    fn run(&mut self, writer: &mut FrameWriter, shared: &Shared) -> Result<(), ProtocolError> {
        let mut message = Vec::new();
        let mut frames = Vec::new();
        loop {
            let channel = self.connection.receive(&mut message)?;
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
            match self.connection.command(&message) {
                Some((_, Command::SubscribeEvent(_))) => {
                    self.connection.send(&Command::GetServerInfo)?;
                }
                Some((_, Command::Reply)) => {
                    let reply = self.connection.reply(&message);
                    // The empty reply to `Subscribe` does not parse as this.
                    if let Ok(protocol::ServerInfo {
                        default_sink_name, ..
                    }) = reply
                        && default_sink_name != self.output
                    {
                        return Ok(());
                    }
                }
                Some((_, Command::RecordStreamKilled(_))) => {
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
