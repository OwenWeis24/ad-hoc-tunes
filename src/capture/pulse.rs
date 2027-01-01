//! Records from PipeWire or PulseAudio, which both offer a "monitor" of every output.

use std::ffi::{CStr, CString};
use std::time::Duration;

use pulseaudio::protocol::{self, Command, ProtocolError};

use super::{Shared, lock};
use crate::audio::{Frame, FrameWriter};
use crate::domain::SampleRate;
use crate::pulse::{COMMANDS, Connection, FRAME_BYTES, sample_spec};

pub use crate::pulse::{Error, Service, service};

/// The monitor of whichever output is the default.
const SOURCE: &CStr = c"@DEFAULT_MONITOR@";
/// How much audio the server collects before it delivers it.
const FRAGMENT: Duration = Duration::from_millis(20);

/// One connection with one record stream.
pub struct Recording {
    connection: Connection,
    stream: u32,
    output: Option<CString>,
}

impl Recording {
    pub fn open(service: &Service, rate: SampleRate, shared: &Shared) -> Result<Self, Error> {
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
    pub fn run(&mut self, writer: &mut FrameWriter, shared: &Shared) -> Result<(), ProtocolError> {
        let mut message = Vec::new();
        let mut frames = Vec::new();
        loop {
            let channel = self.connection.receive(&mut message)?;
            if channel == self.stream {
                // The service never splits a frame between messages.
                let (samples, _) = message[protocol::DESCRIPTOR_SIZE..].as_chunks();
                frames.clear();
                frames.extend(samples.iter().map(frame));
                shared.write(writer, &frames);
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
