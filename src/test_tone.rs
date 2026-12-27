use std::io::{self, Write};
use std::num::NonZeroUsize;

use crate::audio::{Frame, Tone, frame_ring};
use crate::domain::SampleRate;
use crate::stream::wav_header;

const BLOCK: usize = 1024;
const RING: NonZeroUsize = NonZeroUsize::new(4 * BLOCK).expect("non-zero");

/// Sends a sine through the pipeline (generator, ring, encoder) as a WAV file.
pub fn write_test_tone(
    out: &mut impl Write,
    hz: f64,
    rate: SampleRate,
    frames: u64,
) -> io::Result<()> {
    let header = wav_header(rate, frames)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    out.write_all(&header)?;

    let mut tone = Tone::new(hz, rate);
    let (mut writer, mut reader) = frame_ring(RING);
    let mut generated = [Frame::SILENCE; BLOCK];
    let mut drained = [Frame::SILENCE; BLOCK];
    let mut encoded = [0; BLOCK * Frame::S16LE_BYTES];
    let mut remaining = frames;

    while remaining > 0 {
        let count = usize::try_from(remaining).unwrap_or(BLOCK).min(BLOCK);
        tone.fill(&mut generated[..count]);
        if writer.write(&generated[..count]) != count {
            return Err(io::Error::other("test tone overflowed its ring"));
        }
        let read = reader.read(&mut drained[..count]);
        for (bytes, frame) in encoded
            .as_chunks_mut::<{ Frame::S16LE_BYTES }>()
            .0
            .iter_mut()
            .zip(&drained[..read])
        {
            *bytes = frame.to_s16le();
        }
        out.write_all(&encoded[..read * Frame::S16LE_BYTES])?;
        remaining -= read as u64;
    }
    Ok(())
}
