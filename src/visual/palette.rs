use std::f32::consts::TAU;

type Rgb = (u8, u8, u8);

/// The least luminance that can be seen well on black.
const FAINTEST: f32 = 0.055;

/// Turns the light and hue of a cell into a colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Palette {
    #[default]
    Synthwave,
    /// The green and the amber of old monitors.
    Phosphor,
    Amber,
    Ember,
    Ice,
    Rainbow,
    Paper,
}

impl Palette {
    pub const ALL: [Self; 7] = [
        Self::Synthwave,
        Self::Phosphor,
        Self::Amber,
        Self::Ember,
        Self::Ice,
        Self::Rainbow,
        Self::Paper,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Synthwave => "synthwave",
            Self::Phosphor => "phosphor",
            Self::Amber => "amber",
            Self::Ember => "ember",
            Self::Ice => "ice",
            Self::Rainbow => "rainbow",
            Self::Paper => "paper",
        }
    }

    pub fn find(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|palette| palette.name() == name.to_lowercase())
    }

    pub fn next(self) -> Self {
        let place = Self::ALL.iter().position(|palette| *palette == self);
        Self::ALL[place.map_or(0, |place| (place + 1) % Self::ALL.len())]
    }

    /// The same for a light background: what shines there is dark ink here, in the
    /// hue that the palette has.
    pub fn on_light(self, light: f32, hue: f32) -> Rgb {
        let color = self.color(0.7, hue);
        let wanted = 0.26 - 0.21 * light.clamp(0.0, 1.0);
        let scale = (wanted / luminance(color).max(0.001))
            .powf(1.0 / 2.2)
            .min(1.0);
        let part = |part: u8| (f32::from(part) * scale) as u8;
        (part(color.0), part(color.1), part(color.2))
    }

    /// For a dark background.
    pub fn color(self, light: f32, hue: f32) -> Rgb {
        // The character already shows how dark it is; the colour must stay visible.
        let light = 0.45 + 0.55 * light.clamp(0.0, 1.0);
        let one = |dark: Rgb, bright: Rgb| mix(dark, bright, light);
        let color = match self {
            Self::Synthwave => {
                // From cyan over violet to pink and back.
                let part = 0.5 - 0.5 * (hue * TAU).cos();
                let color = if part < 0.5 {
                    mix((40, 225, 255), (150, 90, 255), part * 2.0)
                } else {
                    mix((150, 90, 255), (255, 80, 190), part * 2.0 - 1.0)
                };
                mix((12, 6, 40), color, light)
            }
            Self::Phosphor => one((0, 30, 8), (120, 255, 140)),
            Self::Amber => one((40, 16, 0), (255, 190, 60)),
            Self::Ember => {
                if light < 0.65 {
                    mix((165, 25, 0), (255, 90, 0), (light - 0.45) / 0.2)
                } else {
                    mix((255, 90, 0), (255, 245, 170), (light - 0.65) / 0.35)
                }
            }
            Self::Ice => one((4, 24, 70), (215, 245, 255)),
            Self::Rainbow => {
                let wave = |shift: f32| 0.55 + 0.45 * (TAU * (hue + shift)).cos();
                let byte = |part: f32| (part * light * 255.0) as u8;
                (
                    byte(wave(0.0)),
                    byte(wave(-1.0 / 3.0)),
                    byte(wave(1.0 / 3.0)),
                )
            }
            Self::Paper => one((20, 20, 20), (240, 240, 235)),
        };
        // Pure blue and red look much darker than their numbers.
        let missing = (FAINTEST - luminance(color)).max(0.0);
        mix(color, (255, 255, 255), missing * 6.0)
    }
}

fn mix(from: Rgb, to: Rgb, part: f32) -> Rgb {
    let part = part.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * part) as u8;
    (mix(from.0, to.0), mix(from.1, to.1), mix(from.2, to.2))
}

/// The same hue as ink on a light background: what shines becomes dark.
pub(super) fn ink_on_light(color: Rgb) -> Rgb {
    let scale = (0.14 / luminance(color).max(0.001))
        .powf(1.0 / 2.2)
        .min(1.0);
    let part = |part: u8| (f32::from(part) * scale) as u8;
    (part(color.0), part(color.1), part(color.2))
}

/// The brightness that the eye sees, from 0.0 to 1.0, as WCAG defines it.
fn luminance(color: Rgb) -> f32 {
    let linear = |part: u8| (f32::from(part) / 255.0).powf(2.2);
    0.2126 * linear(color.0) + 0.7152 * linear(color.1) + 0.0722 * linear(color.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_can_be_seen_on_dark_and_on_light() {
        for palette in Palette::ALL {
            for hue in 0..40 {
                for light in [0.0, 0.3, 0.6, 1.0] {
                    let hue = hue as f32 / 40.0;
                    let on_black = luminance(palette.color(light, hue)) / 0.05 + 1.0;
                    assert!(on_black >= 1.9, "{palette:?} {hue} {light}: {on_black}");
                    let on_white = 1.05 / (luminance(palette.on_light(light, hue)) + 0.05);
                    assert!(on_white >= 3.0, "{palette:?} {hue} {light}: {on_white}");
                }
            }
        }
    }

    #[test]
    fn on_a_light_background_what_is_bright_becomes_dark() {
        for palette in Palette::ALL {
            let [faint, strong] = [0.0, 1.0].map(|light| luminance(palette.on_light(light, 0.2)));
            assert!(strong < faint * 0.6, "{palette:?}: {faint} {strong}");
        }
    }
}
