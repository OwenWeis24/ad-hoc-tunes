use std::f64::consts::PI;

use super::Frame;

/// Input frames on each side of the filter's centre, per unit of `factor`.
const REACH: usize = 32;
/// Kaiser window shape for about 90 dB of attenuation.
const BETA: f64 = 9.0;

/// Low-pass filter that keeps every `factor`-th frame, for lowering a sample
/// rate by a whole number. Output frame `n` is centred on input frame
/// `n * factor`, provided that `reach()` frames before it were pushed first.
pub struct Decimator {
    factor: usize,
    taps: Vec<f32>,
    window: Vec<Frame>,
}

impl Decimator {
    pub fn new(factor: usize) -> Self {
        let reach = (REACH * factor) as f64;
        let mut taps: Vec<f64> = (0..=2 * REACH * factor)
            .map(|i| {
                let x = i as f64 - reach;
                let phase = PI * x / factor as f64;
                let sinc = if x == 0.0 { 1.0 } else { phase.sin() / phase };
                sinc * bessel_i0(BETA * (1.0 - (x / reach).powi(2)).max(0.0).sqrt())
            })
            .collect();
        let sum: f64 = taps.iter().sum();
        taps.iter_mut().for_each(|tap| *tap /= sum);
        Self {
            factor,
            taps: taps.into_iter().map(|tap| tap as f32).collect(),
            window: Vec::new(),
        }
    }

    /// Input frames needed before and after the centre of an output frame.
    pub fn reach(&self) -> usize {
        REACH * self.factor
    }

    /// Appends to `out` every frame that `input` completes.
    pub fn push(&mut self, input: &[Frame], out: &mut Vec<Frame>) {
        self.window.extend_from_slice(input);
        let mut start = 0;
        while let Some(span) = self.window.get(start..start + self.taps.len()) {
            let mut sum = Frame::SILENCE;
            for (frame, tap) in span.iter().zip(&self.taps) {
                sum.left += frame.left * tap;
                sum.right += frame.right * tap;
            }
            out.push(sum);
            start += self.factor;
        }
        self.window.drain(..start.min(self.window.len()));
    }
}

fn bessel_i0(x: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..40 {
        term *= (x / 2.0 / f64::from(k)).powi(2);
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Tone;
    use crate::domain::SampleRate;

    /// Level of a tone after going from 96 kHz to 48 kHz, relative to before.
    fn gain_db(hz: f64) -> f64 {
        let mut input = vec![Frame::SILENCE; 96_000];
        Tone::new(hz, SampleRate::new(96_000).unwrap()).fill(&mut input);
        let mut decimator = Decimator::new(2);
        let mut out = Vec::new();
        for block in input.chunks(1000) {
            decimator.push(block, &mut out);
        }
        assert_eq!(out.len(), (96_000 - 2 * decimator.reach()).div_ceil(2));
        let power = |frames: &[Frame]| {
            let sum: f64 = frames.iter().map(|f| f64::from(f.left).powi(2)).sum();
            sum / frames.len() as f64
        };
        10.0 * (power(&out) / power(&input)).log10()
    }

    #[test]
    fn keeps_audible_tones_and_removes_what_would_fold_back() {
        for hz in [50.0, 1_000.0, 20_000.0] {
            assert!(gain_db(hz).abs() < 0.1, "{hz} Hz: {} dB", gain_db(hz));
        }
        // 28 kHz and up would fold back to 20 kHz and below.
        for hz in [28_000.0, 40_000.0] {
            assert!(gain_db(hz) < -80.0, "{hz} Hz: {} dB", gain_db(hz));
        }
    }
}
