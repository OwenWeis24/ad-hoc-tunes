//! Shows the picture of a scene as light, or as an endless flight through many
//! copies of it.
//!
//! A copy begins as a point in the middle and grows until it has passed the
//! viewer. All of them show the scene as it is now, so they all keep moving.

use super::neon::{Film, Light, Style};
use super::transition::noise;
use super::{Canvas, Palette};

/// The size of a copy when it appears and when it is gone, where 1 fills the
/// screen.
const FAR: f32 = 0.05;
const NEAR: f32 = 4.0;
/// Seconds from there to there at the usual speed.
const FLIGHT: f64 = 14.0;
/// Parts of the way on which a copy appears and disappears.
const DAWN: f32 = 0.15;
const DUSK: f32 = 0.3;
/// The part of the window, along its edge, in which light fades.
const EDGE: f32 = 0.06;
/// How much each copy is turned against the one before it, and how its hue
/// differs.
const TWIST: f64 = 0.35;
const SHIFT: f64 = 0.13;
/// How many different lights and hues there are.
const LIGHTS: usize = 16;
const HUES: usize = 64;

#[derive(Default)]
pub struct Flight {
    /// How far the copies have come. Every whole number brings a new one.
    way: f64,
    turn: f64,
}

/// The colours of a palette, worked out once for each picture.
struct Colors(Vec<Light>);

impl Colors {
    fn new(palette: Palette) -> Self {
        let mut colors = Vec::with_capacity(LIGHTS * HUES);
        for light in 0..LIGHTS {
            for hue in 0..HUES {
                let light = (light as f32 + 0.5) / LIGHTS as f32;
                let (r, g, b) = palette.color(light, hue as f32 / HUES as f32);
                // Palettes keep dark things visible. Here they may be dark.
                let light = (0.3 + 0.75 * light) / 255.0;
                colors.push([r, g, b].map(|part| f32::from(part) * light));
            }
        }
        Self(colors)
    }

    fn get(&self, light: f32, hue: f32) -> Light {
        let light = ((light * LIGHTS as f32) as usize).min(LIGHTS - 1);
        let hue = (hue.rem_euclid(1.0) * HUES as f32) as usize % HUES;
        self.0[light * HUES + hue]
    }
}

/// Whether a dot of a shaded area is lit. The darker, the fewer are.
fn grain(column: usize, row: usize, light: f32) -> bool {
    const ORDER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    light * 1.6 > (f32::from(ORDER[row % 4 * 4 + column % 4]) + 0.5) / 16.0
}

impl Flight {
    /// Moves on. `speed` is 1 for the usual one, and negative to fly back out.
    pub fn go(&mut self, dt: f32, speed: f32, copies: usize, turn: f32) {
        // More copies on the same way follow each other more closely.
        self.way += f64::from(dt * speed) / FLIGHT * copies as f64;
        self.turn = (self.turn + f64::from(turn * dt)).rem_euclid(std::f64::consts::TAU);
    }

    /// The light of a picture as it is.
    pub fn still(canvas: &Canvas, palette: Palette, style: Style, film: &mut Film) {
        let colors = Colors::new(palette);
        let width = canvas.width().max(1);
        for (n, (cell, light)) in canvas.cells().iter().zip(film.light_mut()).enumerate() {
            let grainy = style == Style::Dots && !cell.is_line();
            if cell.light > 0.03 && (!grainy || grain(n % width, n / width, cell.light)) {
                add(light, colors.get(cell.light, cell.hue));
            }
        }
    }

    /// The light of all the copies.
    pub fn draw(&self, canvas: &Canvas, palette: Palette, copies: usize, film: &mut Film) {
        let colors = Colors::new(palette);
        let (width, height) = (canvas.width(), canvas.height());
        let cells = canvas.cells();
        let middle = (width as f32 / 2.0, height as f32 / 2.0);
        let radius = canvas.unit().max(0.25);
        let zone = (width as f32 * EDGE, height as f32 * EDGE);
        let part = self.way.rem_euclid(1.0);
        for copy in 0..copies {
            // The one with the number of the whole steps is the youngest.
            let way = ((copy as f64 + part) / copies as f64) as f32;
            let number = self.way.floor() - copy as f64;
            let size = FAR * (NEAR / FAR).powf(way);
            let fade = (way / DAWN).min((1.0 - way) / DUSK).min(1.0);
            let hue = (number * SHIFT).rem_euclid(1.0) as f32;
            let (sin, cos) = (self.turn + number * TWIST).sin_cos();
            let (sin, cos) = (sin as f32 / size, cos as f32 / size);
            // Cells that have grown are drawn as round particles, not as squares.
            let grain = (0.75 / size).max(0.32);
            // Only the part of the window that the copy reaches.
            let reach = radius * RIM * size;
            let rows = span(middle.1, reach, height);
            let columns = span(middle.0, reach * canvas.tall(), width);
            for row in rows {
                let y = (row as f32 + 0.5 - middle.1) * canvas.tall();
                let near = (row as f32 + 0.5).min(height as f32 - row as f32 - 0.5) / zone.1;
                for column in columns.clone() {
                    // Lengths are in columns, because cells can be high.
                    let x = column as f32 + 0.5 - middle.0;
                    let (across, down) = (x * cos + y * sin, y * cos - x * sin);
                    let far = across.hypot(down) / (radius * canvas.tall());
                    if far >= RIM {
                        continue;
                    }
                    let (from_x, from_y) = (across + middle.0, down / canvas.tall() + middle.1);
                    if from_x < 0.0 || from_y < 0.0 {
                        continue;
                    }
                    let (from_column, from_row) = (from_x as usize, from_y as usize);
                    if from_column >= width || from_row >= height {
                        continue;
                    }
                    let cell = cells[from_row * width + from_column];
                    if cell.light <= 0.03 {
                        continue;
                    }
                    let off = (from_x.fract() - 0.5).hypot(from_y.fract() - 0.5);
                    if size > 1.0 && off > grain {
                        continue;
                    }
                    // One after another, or a whole copy would appear at once.
                    let turn = noise(from_column, from_row);
                    let own = (fade * 2.0 - turn).clamp(0.0, 1.0);
                    // Scenes that fill the window get a soft, round edge.
                    let rim = ((RIM - far) / (RIM - 0.8)).min(1.0);
                    let side = (column as f32 + 0.5).min(width as f32 - column as f32 - 0.5);
                    let edge = near.min(side / zone.0).min(1.0);
                    // Dark cells are left out one by one, as on the still picture.
                    if own * rim <= 0.0 || (!cell.is_line() && cell.light * 1.6 < turn) {
                        continue;
                    }
                    let color = colors.get(cell.light, cell.hue + hue);
                    let light = &mut film.light_mut()[row * width + column];
                    add(light, color.map(|part| part * own * rim * edge));
                }
            }
        }
    }
}

/// How far a copy reaches, where 1 is the largest circle in the window.
const RIM: f32 = 1.15;

/// The cells around the middle, without those outside the window.
fn span(middle: f32, reach: f32, length: usize) -> std::ops::Range<usize> {
    let first = (middle - reach).max(0.0) as usize;
    first..((middle + reach).ceil().max(0.0) as usize).min(length)
}

/// The brighter light wins, so that nothing burns out to white.
fn add(light: &mut Light, other: Light) {
    for (light, other) in light.iter_mut().zip(other) {
        *light = light.max(other);
    }
}
