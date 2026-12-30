use std::f32::consts::{PI, TAU};

use super::Frame;
use crate::domain::SampleRate;

const LOWEST_HZ: f32 = 45.0;
const HIGHEST_HZ: f32 = 14_000.0;
/// Levels from this far below full scale up to full scale map to 0.0..=1.0.
const RANGE_DB: f32 = 66.0;
/// Music has less energy in high notes; this evens out the picture.
const TILT_DB_PER_OCTAVE: f32 = 3.0;
const TILT_FROM_HZ: f32 = 1000.0;

/// How strong each band of notes is, from low to high, for display.
pub struct Spectrum {
    window: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Spectrum {
    /// The number of frames that one picture needs.
    pub const FRAMES: usize = 2048;

    pub fn new() -> Self {
        let step = TAU / Self::FRAMES as f32;
        Self {
            window: (0..Self::FRAMES)
                .map(|n| 0.5 - 0.5 * (n as f32 * step).cos())
                .collect(),
            re: vec![0.0; Self::FRAMES],
            im: vec![0.0; Self::FRAMES],
        }
    }

    /// Fills `bands` with levels from 0.0 to 1.0. Missing frames count as silence.
    pub fn analyse(&mut self, frames: &[Frame], rate: SampleRate, bands: &mut [f32]) {
        self.re.fill(0.0);
        self.im.fill(0.0);
        for ((re, window), frame) in self.re.iter_mut().zip(&self.window).zip(frames) {
            *re = (frame.left + frame.right) / 2.0 * window;
        }
        transform(&mut self.re, &mut self.im);

        let hz_per_bin = rate.hz() as f32 / Self::FRAMES as f32;
        let highest = HIGHEST_HZ.min(rate.hz() as f32 / 2.0);
        let count = bands.len() as f32;
        let edge = |band: f32| LOWEST_HZ * (highest / LOWEST_HZ).powf(band / count);
        for (index, band) in bands.iter_mut().enumerate() {
            let (low, high) = (edge(index as f32), edge(index as f32 + 1.0));
            let first = ((low / hz_per_bin).round() as usize).max(1);
            let last = ((high / hz_per_bin).round() as usize)
                .max(first + 1)
                .min(Self::FRAMES / 2);
            let peak = (first.min(last - 1)..last)
                .map(|bin| self.re[bin].hypot(self.im[bin]))
                .fold(0.0, f32::max);
            // A full-scale sine through this window peaks at a quarter of the length.
            let level = 20.0 * (peak * 4.0 / Self::FRAMES as f32).max(1e-9).log10();
            let tilt = TILT_DB_PER_OCTAVE * ((low * high).sqrt() / TILT_FROM_HZ).log2();
            // Silence must stay silence, however much a band is raised.
            *band = ((level + tilt) / RANGE_DB + 1.0).clamp(0.0, 1.0);
        }
    }
}

impl Default for Spectrum {
    fn default() -> Self {
        Self::new()
    }
}

/// The usual in-place Fourier transform for a power of two.
fn transform(re: &mut [f32], im: &mut [f32]) {
    let size = re.len();
    let mut j = 0;
    for i in 1..size {
        let mut bit = size >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut half = 1;
    while half < size {
        for k in 0..half {
            let (sin, cos) = (-PI * k as f32 / half as f32).sin_cos();
            for a in (k..size).step_by(2 * half) {
                let b = a + half;
                let (x, y) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        half *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Tone;

    fn levels(hz: f64) -> Vec<f32> {
        let mut frames = vec![Frame::SILENCE; Spectrum::FRAMES];
        Tone::new(hz, SampleRate::CD).fill(&mut frames);
        let mut bands = vec![0.0; 32];
        Spectrum::new().analyse(&frames, SampleRate::CD, &mut bands);
        bands
    }

    #[test]
    fn a_tone_shows_in_its_own_band() {
        for hz in [110.0f32, 440.0, 1000.0, 5000.0] {
            let bands = levels(hz.into());
            let loudest = (0..32).max_by(|a, b| bands[*a].total_cmp(&bands[*b]));
            let expected = 32.0 * (hz / LOWEST_HZ).log2() / (HIGHEST_HZ / LOWEST_HZ).log2();
            let distance = loudest.unwrap() as f32 + 0.5 - expected;
            assert!(distance.abs() < 1.5, "{hz} Hz: {distance}");
            assert!(bands[loudest.unwrap()] > 0.6);
        }
    }

    #[test]
    fn silence_shows_nothing() {
        let mut bands = vec![1.0; 9];
        Spectrum::new().analyse(&[], SampleRate::CD, &mut bands);
        assert_eq!(bands, [0.0; 9]);
    }
}
