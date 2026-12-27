use std::fmt;

use crate::audio::Frame;
use crate::domain::SampleRate;

pub const WAV_HEADER_BYTES: usize = 44;
const RIFF_OVERHEAD: u32 = WAV_HEADER_BYTES as u32 - 8;
const CHANNELS: u16 = 2;
const BITS: u16 = 16;
const FRAME_BYTES: u16 = Frame::S16LE_BYTES as u16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLongForWav;

impl fmt::Display for TooLongForWav {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("audio does not fit in a WAV file, whose sizes are 32-bit")
    }
}

impl std::error::Error for TooLongForWav {}

/// The most frames that one WAV resource can hold: over 6 hours at 48 kHz.
pub const fn longest_wav() -> u64 {
    ((u32::MAX - RIFF_OVERHEAD) / FRAME_BYTES as u32) as u64
}

/// Header for exactly `frames` frames of 16-bit stereo PCM.
pub fn wav_header(rate: SampleRate, frames: u64) -> Result<[u8; WAV_HEADER_BYTES], TooLongForWav> {
    let data = frames
        .checked_mul(u64::from(FRAME_BYTES))
        .and_then(|bytes| u32::try_from(bytes).ok())
        .ok_or(TooLongForWav)?;
    let riff = data.checked_add(RIFF_OVERHEAD).ok_or(TooLongForWav)?;
    let byte_rate = rate
        .hz()
        .checked_mul(u32::from(FRAME_BYTES))
        .ok_or(TooLongForWav)?;

    let mut header = [0; WAV_HEADER_BYTES];
    let fields: [&[u8]; 13] = [
        b"RIFF",
        &riff.to_le_bytes(),
        b"WAVE",
        b"fmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &CHANNELS.to_le_bytes(),
        &rate.hz().to_le_bytes(),
        &byte_rate.to_le_bytes(),
        &FRAME_BYTES.to_le_bytes(),
        &BITS.to_le_bytes(),
        b"data",
        &data.to_le_bytes(),
    ];
    let mut at = 0;
    for field in fields {
        header[at..at + field.len()].copy_from_slice(field);
        at += field.len();
    }
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_limit_is_exact() {
        let max = longest_wav();
        assert!(wav_header(SampleRate::CD, max).is_ok());
        assert_eq!(wav_header(SampleRate::CD, max + 1), Err(TooLongForWav));
        assert_eq!(wav_header(SampleRate::CD, u64::MAX), Err(TooLongForWav));
    }
}
