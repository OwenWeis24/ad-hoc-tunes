use std::f32::consts::TAU;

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
    /// Cosine and sine of every angle that the transform needs.
    angles: Vec<(f32, f32)>,
    re: Vec<f32>,
    im: Vec<f32>,
    /// The square of how strong each frequency is.
    power: Vec<f32>,
    rate: SampleRate,
    /// Of every band the first and last frequency, and how much it is raised.
    places: Vec<(usize, usize, f32)>,
    /// For which rate and how many bands those are.
    places_for: Option<(SampleRate, usize)>,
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
            angles: (0..Self::FRAMES / 2)
                .map(|n| (-(n as f32) * step).sin_cos())
                .map(|(sin, cos)| (cos, sin))
                .collect(),
            re: vec![0.0; Self::FRAMES],
            im: vec![0.0; Self::FRAMES],
            power: vec![0.0; Self::FRAMES / 2],
            rate: SampleRate::CD,
            places: Vec::new(),
            places_for: None,
        }
    }

    /// Fills `bands` with levels from 0.0 to 1.0. Missing frames count as silence.
    pub fn analyse(&mut self, frames: &[Frame], rate: SampleRate, bands: &mut [f32]) {
        self.hear(frames, rate);
        self.levels(1.0, bands);
    }

    /// Takes in what `levels` then tells about.
    pub fn hear(&mut self, frames: &[Frame], rate: SampleRate) {
        self.rate = rate;
        self.re.fill(0.0);
        self.im.fill(0.0);
        for ((re, window), frame) in self.re.iter_mut().zip(&self.window).zip(frames) {
            *re = (frame.left + frame.right) / 2.0 * window;
        }
        transform(&mut self.re, &mut self.im, &self.angles);
        for (power, (re, im)) in self.power.iter_mut().zip(self.re.iter().zip(&self.im)) {
            *power = re * re + im * im;
        }
    }

    /// The bands of what was heard last, as if it had been `gain` times as loud.
    pub fn levels(&mut self, gain: f32, bands: &mut [f32]) {
        let wanted = Some((self.rate, bands.len()));
        if self.places_for != wanted {
            self.places = places(self.rate, bands.len());
            self.places_for = wanted;
        }
        for (band, (first, last, tilt)) in bands.iter_mut().zip(&self.places) {
            let peak = self.power[*first..*last]
                .iter()
                .copied()
                .fold(0.0, f32::max);
            let peak = peak.sqrt() * gain;
            // A full-scale sine through this window peaks at a quarter of the length.
            let level = 20.0 * (peak * 4.0 / Self::FRAMES as f32).max(1e-9).log10();
            // Silence must stay silence, however much a band is raised.
            *band = ((level + tilt) / RANGE_DB + 1.0).clamp(0.0, 1.0);
        }
    }
}

fn places(rate: SampleRate, count: usize) -> Vec<(usize, usize, f32)> {
    let hz_per_bin = rate.hz() as f32 / Spectrum::FRAMES as f32;
    let highest = HIGHEST_HZ.min(rate.hz() as f32 / 2.0);
    let edge = |band: usize| LOWEST_HZ * (highest / LOWEST_HZ).powf(band as f32 / count as f32);
    let place = |band: usize| {
        let (low, high) = (edge(band), edge(band + 1));
        let first = ((low / hz_per_bin).round() as usize).max(1);
        let last = ((high / hz_per_bin).round() as usize)
            .max(first + 1)
            .min(Spectrum::FRAMES / 2);
        let tilt = TILT_DB_PER_OCTAVE * ((low * high).sqrt() / TILT_FROM_HZ).log2();
        (first.min(last - 1), last, tilt)
    };
    (0..count).map(place).collect()
}

impl Default for Spectrum {
    fn default() -> Self {
        Self::new()
    }
}

/// The usual in-place Fourier transform for a power of two. `angles` has the cosine
/// and sine for half a turn in as many steps as half the size.
fn transform(re: &mut [f32], im: &mut [f32], angles: &[(f32, f32)]) {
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
            let (cos, sin) = angles[k * (size / 2 / half)];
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
