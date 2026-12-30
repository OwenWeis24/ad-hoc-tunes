//! How one wallpaper turns into the next. Both keep flying, and the light of one
//! gives way to that of the other.

use crate::visual::{Dice, Light, noise};

/// The last one stands for another one each time.
pub const TRANSITIONS: [&str; 5] = ["fade", "iris", "wipe", "dissolve", "surprise"];

/// How wide the soft edge of an iris or a wipe is.
const SOFT: f32 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    Fade,
    /// The new one opens from the middle.
    Iris,
    Wipe,
    Dissolve,
}

impl Transition {
    /// By its place in `TRANSITIONS`.
    pub fn pick(choice: usize, dice: &mut Dice) -> Self {
        let all = [Self::Fade, Self::Iris, Self::Wipe, Self::Dissolve];
        all.get(choice)
            .copied()
            .unwrap_or(all[dice.below(all.len())])
    }

    /// Mixes the light of the next wallpaper into that of the last one. `part`
    /// goes from 0.0 to 1.0.
    pub fn mix(self, part: f32, light: &mut [Light], next: &[Light], width: usize) {
        let width = width.max(1);
        let height = (light.len() / width).max(1);
        let part = part.clamp(0.0, 1.0);
        for (n, (light, next)) in light.iter_mut().zip(next).enumerate() {
            let (column, row) = (n % width, n / width);
            let x = (column as f32 + 0.5) / width as f32;
            let y = (row as f32 + 0.5) / height as f32;
            let front = |at: f32| ((part * (1.0 + SOFT) - at) / SOFT).clamp(0.0, 1.0);
            let share = match self {
                // Not all dots at the same moment, which would look like a blink.
                Self::Fade => (part * 1.7 - 0.7 * noise(column, row)).clamp(0.0, 1.0),
                Self::Iris => front((x - 0.5).hypot(y - 0.5) * std::f32::consts::SQRT_2),
                Self::Wipe => front((x + y) / 2.0),
                Self::Dissolve => f32::from(u8::from(noise(column, row) < part)),
            };
            // Both are bright in the middle of it, so that it never gets dark.
            let (old, new) = ((2.0 - 2.0 * share).min(1.0), (2.0 * share).min(1.0));
            for (light, next) in light.iter_mut().zip(next) {
                *light = (*light * old).max(next * new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_change_begins_with_the_old_and_ends_with_the_new_and_never_gets_dark() {
        let (old, new) = ([[0.9, 0.1, 0.0]; 600], [[0.0, 0.2, 0.8]; 600]);
        let mut dice = Dice::new(2);
        for choice in 0..4 {
            let change = Transition::pick(choice, &mut dice);
            let at = |part: f32| {
                let mut light = old;
                change.mix(part, &mut light, &new, 30);
                light
            };
            assert_eq!((at(0.0), at(1.0)), (old, new), "{change:?}");
            for step in 0..=20 {
                let light = at(step as f32 / 20.0);
                assert!(light.iter().all(|light| light[0].max(light[2]) > 0.75));
            }
        }
    }
}
