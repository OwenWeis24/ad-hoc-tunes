//! Sends the test tone to a Sonos group.

use std::net::SocketAddrV4;
use std::thread;
use std::time::Duration;

use crate::audio::Frame;
use crate::cast::{Cast, Failure, Resource, Timing};
use crate::domain::SampleRate;
use crate::stream::{Delivery, Kind, WAV_HEADER_BYTES};
use crate::test_tone::write_test_tone;

const TONE_HZ: f64 = 440.0;
const RATE: SampleRate = SampleRate::CD;

/// Plays `seconds` of tone on the group led by `coordinator`, replacing what it
/// was playing, and returns once the speaker has finished. Each stronger
/// level of evidence is passed to `on_delivery` once.
pub fn stream_tone(
    coordinator: SocketAddrV4,
    port: u16,
    seconds: u32,
    timing: Timing,
    mut on_delivery: impl FnMut(Delivery),
) -> Result<(), Failure> {
    let frames = u64::from(seconds) * u64::from(RATE.hz());
    let resource = Resource {
        kind: Kind::Stored,
        bytes: WAV_HEADER_BYTES as u64 + frames * Frame::S16LE_BYTES as u64,
        duration: Duration::from_secs(seconds.into()),
        body: Box::new(move |start, out| {
            let mut out = SkipFirst { out, left: start };
            write_test_tone(&mut out, TONE_HZ, RATE, frames)
        }),
    };
    let mut cast = Cast::start(coordinator, port, resource, timing)?;
    let mut last = None;
    loop {
        let progress = cast.poll()?;
        if last < Some(progress.delivery) {
            on_delivery(progress.delivery);
            last = Some(progress.delivery);
        }
        if progress.finished {
            return Ok(());
        }
        thread::sleep(timing.poll);
    }
}

/// Drops the first bytes: the tone is cheap to generate again from its start.
struct SkipFirst<'a> {
    out: &'a mut dyn std::io::Write,
    left: u64,
}

impl std::io::Write for SkipFirst<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let skipped = usize::try_from(self.left)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        self.left -= skipped as u64;
        if skipped > 0 {
            return Ok(skipped);
        }
        self.out.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}
