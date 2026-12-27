/// One stereo sample pair, nominal range -1.0..=1.0. Buffers hold whole frames,
/// so left and right can never slip out of alignment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub left: f32,
    pub right: f32,
}

impl Frame {
    pub const SILENCE: Self = Self {
        left: 0.0,
        right: 0.0,
    };
    pub const S16LE_BYTES: usize = 4;

    pub fn to_s16le(self) -> [u8; Self::S16LE_BYTES] {
        let [l0, l1] = to_i16(self.left).to_le_bytes();
        let [r0, r1] = to_i16(self.right).to_le_bytes();
        [l0, l1, r0, r1]
    }
}

/// The inverse of dividing by 32768, so 16-bit sources pass through unchanged.
/// Out-of-range input saturates; NaN becomes silence.
fn to_i16(sample: f32) -> i16 {
    (sample * 32_768.0).round() as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_saturates_and_silences_nan() {
        for (input, expected) in [
            (0.0, 0),
            (1.0, i16::MAX),
            (-1.0, i16::MIN),
            (9.0, i16::MAX),
            (f32::NEG_INFINITY, i16::MIN),
            (f32::NAN, 0),
            (0.5, 16_384),
        ] {
            assert_eq!(to_i16(input), expected, "{input}");
        }
    }

    #[test]
    fn every_16_bit_sample_survives() {
        for sample in i16::MIN..=i16::MAX {
            assert_eq!(to_i16(f32::from(sample) / 32_768.0), sample);
        }
    }

    #[test]
    fn bytes_are_little_endian_left_then_right() {
        let frame = Frame {
            left: 1.0,
            right: -1.0,
        };
        assert_eq!(frame.to_s16le(), [0xff, 0x7f, 0x00, 0x80]);
    }
}
