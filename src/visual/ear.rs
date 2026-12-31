use super::quick;
use crate::audio::{Frame, Spectrum};
use crate::domain::SampleRate;

pub const BANDS: usize = 48;
/// How many samples of the wave scenes get to see.
pub const WAVE: usize = 1024;

/// Sound in the form that pictures need: everything is 0.0 to 1.0 whatever the
/// volume, except the wave, which is -1.0 to 1.0.
#[derive(Clone, Debug)]
pub struct Sound {
    /// From low to high notes.
    pub bands: [f32; BANDS],
    pub wave: Vec<f32>,
    pub level: f32,
    pub bass: f32,
    pub treble: f32,
    /// 1.0 when a beat hits, and then falling.
    pub beat: f32,
    /// The same, for how fast things move.
    pub rush: f32,
    /// A beat has just hit.
    pub hit: bool,
    /// How loud it is now, compared to the loudest moment of the last while.
    pub loudness: f32,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            bands: [0.0; BANDS],
            wave: vec![0.0; WAVE],
            level: 0.0,
            bass: 0.0,
            treble: 0.0,
            beat: 0.0,
            rush: 0.0,
            hit: false,
            loudness: 0.0,
        }
    }
}

impl Sound {
    /// The strength at a place between the lowest (0.0) and highest note (1.0).
    pub fn at(&self, place: f32) -> f32 {
        let place = place.clamp(0.0, 1.0) * (BANDS - 1) as f32;
        let (low, part) = (place as usize, place - place as usize as f32);
        self.bands[low] * (1.0 - part) + self.bands[(low + 1).min(BANDS - 1)] * part
    }

    /// The same on a circle, where both ends must meet: low, high and low again.
    pub fn around(&self, turn: f32) -> f32 {
        let turn = quick::part(turn);
        self.at(1.0 - (turn * 2.0 - 1.0).abs())
    }
}

/// Quieter than this counts as silence and is not made louder.
const FAINT: f32 = 0.004;
/// Bands this far below the strongest one of late are shown as nothing.
const SPAN: f32 = 0.6;

/// Turns samples into `Sound`, and adapts to quiet and loud music.
pub struct Ear {
    spectrum: Spectrum,
    pub sound: Sound,
    /// The spectrum as it is, without adapting.
    pub exact: [f32; BANDS],
    /// The latest samples, made as loud as they can be.
    even: Vec<Frame>,
    /// The loudest sample and the strongest band of late.
    peak: f32,
    /// Like `peak`, but it remembers for longer, so that a gap stays a gap.
    memory: f32,
    top: f32,
    /// The usual strength of the bass, to tell a beat from a hum.
    hum: f32,
    since_beat: f32,
}

impl Ear {
    pub fn new() -> Self {
        Self {
            spectrum: Spectrum::new(),
            sound: Sound::default(),
            exact: [0.0; BANDS],
            even: Vec::new(),
            peak: FAINT,
            memory: FAINT,
            top: 0.0,
            hum: 0.0,
            since_beat: 0.0,
        }
    }

    /// Takes the latest samples, `dt` seconds after the last call. No samples
    /// mean silence.
    pub fn hear(&mut self, frames: &[Frame], rate: SampleRate, dt: f32) {
        self.spectrum.hear(frames, rate);
        self.spectrum.levels(1.0, &mut self.exact);
        let loudest = frames
            .iter()
            .map(|frame| frame.left.abs().max(frame.right.abs()))
            .filter(|sample| sample.is_finite())
            .fold(0.0, f32::max);
        // Up at once, down over some seconds.
        let fade = (-dt / 4.0).exp();
        self.peak = loudest.max(self.peak * fade).max(FAINT);
        self.memory = loudest.max(self.memory * (-dt / 30.0).exp()).max(FAINT);
        self.even.clear();
        self.even.extend(frames.iter().map(|frame| Frame {
            left: frame.left / self.peak,
            right: frame.right / self.peak,
        }));
        let mut bands = [0.0; BANDS];
        self.spectrum.levels(1.0 / self.peak, &mut bands);
        let strongest = bands.iter().copied().fold(0.0, f32::max);
        self.top = strongest.max(self.top * fade);

        let sound = &mut self.sound;
        let tail = &self.even[frames.len().saturating_sub(WAVE)..];
        sound.wave.fill(0.0);
        for (out, frame) in sound.wave.iter_mut().zip(tail) {
            *out = ((frame.left + frame.right) / 2.0).clamp(-1.0, 1.0);
        }
        let audible = loudest > FAINT;
        sound.loudness = if audible { loudest / self.memory } else { 0.0 };
        for (band, now) in sound.bands.iter_mut().zip(bands) {
            let wanted = if audible && now > 0.0 {
                ((now - self.top) / SPAN + 1.0).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let speed = if wanted > *band { 30.0 } else { 6.0 };
            *band += (wanted - *band) * (1.0 - (-dt * speed).exp());
        }
        let mean = |bands: &[f32]| bands.iter().sum::<f32>() / bands.len() as f32;
        sound.level = mean(&sound.bands);
        sound.bass = mean(&sound.bands[..10]);
        sound.treble = mean(&sound.bands[30..]);

        self.since_beat += dt;
        sound.beat *= (-dt * 5.0).exp();
        sound.hit = sound.bass > self.hum * 1.15 + 0.06 && self.since_beat > 0.22;
        if sound.hit {
            sound.beat = 1.0;
            self.since_beat = 0.0;
        }
        sound.rush = sound.beat;
        self.hum += (sound.bass - self.hum) * (1.0 - (-dt * 3.0).exp());
    }
}

impl Default for Ear {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 30.0;

    fn note(hz: f32, loudness: f32) -> Vec<Frame> {
        (0..Spectrum::FRAMES)
            .map(|n| {
                let sample = loudness * (std::f32::consts::TAU * hz * n as f32 / 44_100.0).sin();
                Frame {
                    left: sample,
                    right: sample,
                }
            })
            .collect()
    }

    #[test]
    fn quiet_and_loud_music_look_alike_and_silence_is_calm() {
        let levels = [0.03, 0.9].map(|loudness| {
            let mut ear = Ear::new();
            for _ in 0..30 {
                ear.hear(&note(200.0, loudness), SampleRate::CD, DT);
            }
            assert!(ear.sound.wave.iter().any(|sample| *sample > 0.95));
            ear.sound.level
        });
        assert!((levels[0] - levels[1]).abs() < 0.12, "{levels:?}");
        let mut ear = Ear::new();
        for _ in 0..90 {
            ear.hear(&[], SampleRate::CD, DT);
            assert_eq!((ear.sound.level, ear.sound.beat), (0.0, 0.0));
        }
    }

    #[test]
    fn a_drum_is_counted_and_a_hum_is_not() {
        let count = |loud: fn(usize) -> bool| {
            let mut ear = Ear::new();
            let (drum, rest) = (note(70.0, 0.8), note(3000.0, 0.1));
            let mut beats = 0;
            for n in 0..300 {
                ear.hear(if loud(n) { &drum } else { &rest }, SampleRate::CD, DT);
                beats += usize::from(ear.sound.beat == 1.0);
            }
            beats
        };
        // Two hits per second for ten seconds.
        let drums = count(|n| n % 15 < 3);
        assert!((18..=22).contains(&drums), "{drums}");
        assert!(count(|_| true) <= 2);
    }
}
