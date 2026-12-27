use std::num::NonZeroU32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleRate(NonZeroU32);

impl SampleRate {
    pub const CD: Self = match NonZeroU32::new(44_100) {
        Some(hz) => Self(hz),
        None => unreachable!(),
    };

    pub fn new(hz: u32) -> Option<Self> {
        NonZeroU32::new(hz).map(Self)
    }

    pub const fn hz(self) -> u32 {
        self.0.get()
    }
}
