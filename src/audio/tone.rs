use std::f64::consts::TAU;

use super::Frame;
use crate::domain::SampleRate;

const AMPLITUDE: f64 = 0.25;

/// Sine test signal, identical in both channels.
pub struct Tone {
    phase: f64,
    step: f64,
}

impl Tone {
    pub fn new(hz: f64, rate: SampleRate) -> Self {
        Self {
            phase: 0.0,
            step: hz / f64::from(rate.hz()),
        }
    }

    pub fn fill(&mut self, out: &mut [Frame]) {
        for frame in out {
            let sample = (AMPLITUDE * (TAU * self.phase).sin()) as f32;
            *frame = Frame {
                left: sample,
                right: sample,
            };
            self.phase = (self.phase + self.step).fract();
        }
    }
}
