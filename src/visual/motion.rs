//! Scenes with a memory: what they show depends on what was there before.

use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

use super::canvas::stroke;
use super::ear::BANDS;
use super::shapes::{Turn, V3, see};
use super::{Canvas, Dice, Scene, Tick};

/// Lines behind each other, each one the spectrum of a moment.
#[derive(Default)]
pub struct Ridges {
    past: VecDeque<[f32; BANDS]>,
    due: f32,
    /// How many lines there have been.
    count: usize,
}

impl Scene for Ridges {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        const LINES: usize = 26;
        let sound = tick.sound;
        self.due += tick.dt * (6.0 + 6.0 * sound.level + 2.0 * sound.rush);
        let steep = 0.3 * (1.0 + 0.35 * sound.bass);
        if self.past.is_empty() {
            // Begins as a calm sea and not as an empty screen.
            self.past.resize(LINES + 1, [0.0; BANDS]);
            self.count = 1000;
        }
        while self.due >= 1.0 {
            self.due -= 1.0;
            self.count += 1;
            self.past.push_front(tick.sound.bands);
            self.past.truncate(LINES + 1);
        }
        let (width, height) = (canvas.width() as f32, canvas.height() as f32);
        // Nothing may be drawn below the highest line in front of it.
        let mut horizon = vec![height; canvas.width()];
        for (index, bands) in self.past.iter().enumerate() {
            let away = (index as f32 + self.due) / LINES as f32;
            if away > 1.0 {
                break;
            }
            let base = height * (0.97 - 0.72 * away.powf(0.8));
            let shrink = 1.0 - 0.45 * away;
            // Every line keeps its own ripples while it moves away.
            let own = ((self.count - index) % 1000) as f32;
            let mut last: Option<f32> = None;
            for (column, horizon) in horizon.iter_mut().enumerate() {
                // -1.0 to 1.0 along the line, low notes in the middle.
                let x = ((column as f32 + 0.5) / width * 2.0 - 1.0) / shrink;
                if x.abs() > 1.0 {
                    continue;
                }
                let place = x.abs() * (BANDS - 1) as f32;
                let (low, part) = (place as usize, place.fract());
                let level = bands[low] * (1.0 - part) + bands[(low + 1).min(BANDS - 1)] * part;
                let calm = 0.5 + 0.5 * (x * PI).cos();
                // Waves run along the lines, and light over them, as fast as the
                // music is loud.
                let run = tick.flow as f32 * 5.0;
                let tremble = (0.03 + 0.05 * sound.level + 0.06 * sound.beat)
                    * (x * 23.0 + own * 1.7 - run).sin();
                let gleam = 1.0 + 0.45 * sound.level.sqrt() * (x * 7.0 + own * 0.9 - run).sin();
                let row =
                    base - height * steep * shrink * calm * (level * level + tremble).max(0.0);
                let slope = last.map_or(0.0, |last| row - last);
                last = Some(row);
                if row < *horizon {
                    let ink = if slope.abs() < 0.25 {
                        b'_'
                    } else {
                        stroke(1.0, slope)
                    };
                    let light = (1.0 - 0.75 * away) * (0.45 + 0.7 * level * calm) * gleam;
                    // A steep line needs more than one character per column.
                    let bottom = (row + slope.abs().max(1.0)).min(*horizon);
                    let mut at = row;
                    while at < bottom {
                        canvas.set(
                            column as f32,
                            at,
                            0.0,
                            light,
                            0.1 + 0.6 * level + away * 0.3,
                            ink,
                        );
                        at += 1.0;
                    }
                    *horizon = row;
                }
            }
        }
    }
}

/// The wave against itself a moment and two moments later. Pure notes give
/// loops, chords give woven baskets, noise gives a ball.
#[derive(Default)]
pub struct Scope {
    past: VecDeque<Vec<f32>>,
}

impl Scene for Scope {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        const KEPT: usize = 4;
        const DELAY: usize = 26;
        // Silence has no shape. A slow figure takes over as the wave gets flat.
        let mut wave = tick.sound.wave.clone();
        let flat = 1.0
            - wave
                .iter()
                .fold(0.0f32, |most, part| most.max(part.abs()))
                .min(1.0);
        if flat > 0.0 {
            let phase = tick.turn(0.6);
            for (n, sample) in wave.iter_mut().enumerate() {
                let t = n as f32 / 1024.0 * TAU;
                *sample += flat * 0.55 * ((9.0 * t + phase).sin() + (14.0 * t - 2.0 * phase).sin());
            }
        }
        self.past.push_front(wave);
        self.past.truncate(KEPT);
        let turn = Turn::new(tick.turn(0.31), tick.turn(0.47));
        let size = 0.72 * (1.0 + 0.15 * tick.sound.bass);
        for (age, wave) in self.past.iter().enumerate().rev() {
            let fade = 1.0 - age as f32 / KEPT as f32;
            let mut last = None;
            for (n, x) in wave
                .iter()
                .enumerate()
                .take(wave.len().saturating_sub(2 * DELAY))
            {
                let point = [*x, wave[n + DELAY], wave[n + 2 * DELAY]].map(|part| part * size);
                let (x, y, near) = see(turn.apply(point));
                // The latest trace lies on top of its own afterglow.
                let here = (x, y, near + fade * 10.0);
                if let Some(last) = last {
                    let light = fade * fade * (0.35 + (near - 0.8) * 1.2 + 0.3 * tick.sound.beat);
                    canvas.line(
                        last,
                        here,
                        light.max(0.1),
                        n as f32 / 1000.0 + 0.1 * age as f32,
                        false,
                    );
                }
                last = Some(here);
            }
        }
        // The empty cube of axes, like the grid of an old instrument.
        for axis in 0..3 {
            for step in -10i8..=10 {
                let mut point = [0.0; 3];
                point[axis] = f32::from(step) * 0.09;
                let (x, y, _) = see(turn.apply(point));
                let (column, row) = canvas.place(x, y);
                let ink = if step == 0 { b'+' } else { b'.' };
                canvas.set(column, row, 0.0, 0.25, 0.6, ink);
            }
        }
    }
}

/// How a point moves at each place, and how to fit the path into the picture.
struct Law {
    flow: fn(V3) -> V3,
    pace: f32,
    centre: V3,
    size: f32,
}

const LAWS: [Law; 4] = [
    // Lorenz
    Law {
        flow: |[x, y, z]| [10.0 * (y - x), x * (28.0 - z) - y, x * y - 8.0 / 3.0 * z],
        pace: 0.007,
        centre: [0.0, 0.0, 25.0],
        size: 27.0,
    },
    // Aizawa
    Law {
        flow: |[x, y, z]| {
            [
                (z - 0.7) * x - 3.5 * y,
                3.5 * x + (z - 0.7) * y,
                0.6 + 0.95 * z - z * z * z / 3.0 - (x * x + y * y) * (1.0 + 0.25 * z)
                    + 0.1 * z * x * x * x,
            ]
        },
        pace: 0.014,
        centre: [0.0, 0.0, 0.7],
        size: 1.6,
    },
    // Thomas
    Law {
        flow: |[x, y, z]| [y.sin() - 0.19 * x, z.sin() - 0.19 * y, x.sin() - 0.19 * z],
        pace: 0.1,
        centre: [0.0, 0.0, 0.0],
        size: 4.6,
    },
    // Halvorsen
    Law {
        flow: |[x, y, z]| {
            [
                -1.89 * x - 4.0 * y - 4.0 * z - y * y,
                -1.89 * y - 4.0 * z - 4.0 * x - z * z,
                -1.89 * z - 4.0 * x - 4.0 * y - x * x,
            ]
        },
        pace: 0.008,
        centre: [-3.0, -3.0, -3.0],
        size: 10.0,
    },
];

pub struct Attractor {
    law: usize,
    sparks: Vec<V3>,
    /// Where the sparks were, in the coordinates of the screen.
    trail: VecDeque<Vec<V3>>,
    dice: Dice,
}

impl Default for Attractor {
    fn default() -> Self {
        Self {
            law: usize::MAX,
            sparks: Vec::new(),
            trail: VecDeque::new(),
            dice: Dice::new(77),
        }
    }
}

impl Scene for Attractor {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        const SPARKS: usize = 420;
        const TRAIL: usize = 26;
        let index = tick.turn_of(LAWS.len(), 14.0);
        let law = &LAWS[index];
        let dice = &mut self.dice;
        let fresh = self.sparks.is_empty();
        if fresh {
            self.sparks = (0..SPARKS)
                .map(|_| std::array::from_fn(|i| law.centre[i] + (dice.roll() - 0.5) * law.size))
                .collect();
        } else if let Some(old) = LAWS.get(self.law).filter(|_| index != self.law) {
            // The sparks stay where they are on the screen, and from there flow
            // into the new shape.
            for p in &mut self.sparks {
                *p = std::array::from_fn(|i| {
                    law.centre[i] + (p[i] - old.centre[i]) / old.size * law.size
                });
            }
        }
        self.law = index;
        let sound = tick.sound;
        // Without a start in advance, the shape would first look like dust.
        let rounds = if fresh { 150 } else { 2 };
        let step = law.pace * (0.35 + 1.1 * sound.level + 0.9 * sound.rush).min(1.6);
        for _ in 0..rounds {
            for n in 0..self.sparks.len() {
                let mut p = self.sparks[n];
                let slope = (law.flow)(p);
                let middle = std::array::from_fn(|i| p[i] + slope[i] * step / 2.0);
                let slope = (law.flow)(middle);
                p = std::array::from_fn(|i| p[i] + slope[i] * step);
                let lost = |p: &V3| !(0..3).all(|i| (p[i] - law.centre[i]).abs() < law.size * 2.5);
                if lost(&p) {
                    // Joins another one, which is on the right path.
                    p = self.sparks[dice.below(SPARKS)];
                    if lost(&p) {
                        p = std::array::from_fn(|i| {
                            law.centre[i] + (dice.roll() - 0.5) * law.size * 0.5
                        });
                    }
                }
                self.sparks[n] = p;
            }
            let on_screen = |p: &V3| std::array::from_fn(|i| (p[i] - law.centre[i]) / law.size);
            self.trail
                .push_front(self.sparks.iter().map(on_screen).collect());
            self.trail.truncate(TRAIL);
        }
        let turn = Turn::new(tick.turn(0.23) + 0.6, tick.turn(0.4));
        let size = 1.0 + 0.12 * sound.bass;
        for (age, sparks) in self.trail.iter().enumerate() {
            let fade = 1.0 - age as f32 / TRAIL as f32;
            for (n, p) in sparks.iter().enumerate() {
                let (x, y, near) = see(turn.apply(p.map(|part| part * size)));
                let place = n as f32 / SPARKS as f32;
                let light = fade * near * (0.13 + 0.3 * sound.at(place) + 0.12 * sound.beat);
                canvas.glow(x, y, light, place * 0.6 + 0.3 * fade);
            }
        }
    }
}

/// Seeds placed as a sunflower does it: each one turned by the golden angle.
pub struct Sunflower;

impl Scene for Sunflower {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        const SEEDS: usize = 1100;
        /// The fraction of a turn that never lines up.
        const GOLDEN: f64 = 0.381_966_011_250_105;
        let sound = tick.sound;
        // A tiny change of the angle winds the pattern into ever new spirals.
        let angle = GOLDEN + 0.0035 * (tick.flow * 0.11).sin();
        let spin = tick.turn(0.2);
        for seed in 0..SEEDS {
            let place = (seed as f32 + 0.5) / SEEDS as f32;
            let radius = place.sqrt();
            let strength = sound.at(1.0 - (1.0 - radius) * 1.1);
            let low = sound.at(radius);
            let turn = (seed as f64 * angle).fract() as f32 * TAU + spin;
            let wave = 1.0 + 0.09 * low + 0.05 * sound.beat + 0.05 * sound.bass;
            let (x, y) = (radius * wave * turn.cos(), radius * wave * turn.sin());
            let (column, row) = canvas.place(x, y);
            let light = 0.22 + 0.25 * radius + 0.75 * low.max(strength * 0.4);
            let ink = b".:o*O8@"[((light * 7.0) as usize).min(6)];
            canvas.set(
                column,
                row,
                light,
                light,
                radius - tick.turn(0.3) / TAU,
                ink,
            );
        }
    }
}

/// Heat that rises, cools and drifts, with the spectrum as fuel.
pub struct Fire {
    heat: Vec<f32>,
    size: (usize, usize),
    due: f32,
    dice: Dice,
}

impl Default for Fire {
    fn default() -> Self {
        Self {
            heat: Vec::new(),
            size: (0, 0),
            due: 0.0,
            dice: Dice::new(5),
        }
    }
}

impl Scene for Fire {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let (width, height) = (canvas.width(), canvas.height());
        if self.size != (width, height) {
            self.size = (width, height);
            self.heat = vec![0.0; width * height];
            // Lit before anyone looks.
            self.due += height as f32 * 1.5;
        }
        let sound = tick.sound;
        self.due += tick.dt * (24.0 + 12.0 * sound.level + 8.0 * sound.rush);
        let cooling = 1.9 / height as f32;
        while self.due >= 1.0 {
            self.due -= 1.0;
            for column in 0..width {
                // Low notes burn in the middle.
                let x = (column as f32 / width as f32 * 2.0 - 1.0).abs();
                let fuel = 0.5 + 0.7 * sound.at(x) + 0.25 * sound.beat + 0.2 * sound.bass;
                let flicker = 0.75 + 0.35 * self.dice.roll();
                self.heat[(height - 1) * width + column] = (fuel * flicker).min(1.25);
            }
            for row in 1..height {
                for column in 0..width {
                    let drift = self.dice.below(3) as isize - 1;
                    let to = column.saturating_add_signed(drift).min(width - 1);
                    let heat = self.heat[row * width + column];
                    let cooler = heat - self.dice.roll() * cooling * 1.35;
                    self.heat[(row - 1) * width + to] = cooler.max(0.0);
                }
            }
        }
        for row in 0..height {
            for column in 0..width {
                let heat = self.heat[row * width + column];
                if heat > 0.04 {
                    canvas.set(column as f32, row as f32, 0.0, heat, 0.75 - heat * 0.6, 0);
                }
            }
        }
    }
}

/// Conway's rules on a field whose edges meet.
pub struct Life {
    /// How many rounds a cell has lived, or 0.
    age: Vec<u16>,
    /// What is left to see of cells that died.
    ghost: Vec<f32>,
    size: (usize, usize),
    due: f32,
    dice: Dice,
}

impl Default for Life {
    fn default() -> Self {
        Self {
            age: Vec::new(),
            ghost: Vec::new(),
            size: (0, 0),
            due: 0.0,
            dice: Dice::new(1970),
        }
    }
}

impl Life {
    /// Small patterns that grow for a long time or fly away.
    const SEEDS: [&'static [(usize, usize)]; 4] = [
        // glider
        &[(1, 0), (2, 1), (0, 2), (1, 2), (2, 2)],
        // R-pentomino
        &[(1, 0), (2, 0), (0, 1), (1, 1), (1, 2)],
        // acorn
        &[(1, 0), (3, 1), (0, 2), (1, 2), (4, 2), (5, 2), (6, 2)],
        // lightweight spaceship
        &[
            (1, 0),
            (4, 0),
            (0, 1),
            (0, 2),
            (4, 2),
            (0, 3),
            (1, 3),
            (2, 3),
            (3, 3),
        ],
    ];

    fn plant(&mut self) {
        let (width, height) = self.size;
        let (left, top) = (self.dice.below(width), self.dice.below(height));
        let seed = Self::SEEDS[self.dice.below(Self::SEEDS.len())];
        let mirrored = self.dice.roll() < 0.5;
        for (x, y) in seed {
            let x = if mirrored { 7 - x } else { *x };
            self.age[(top + y) % height * width + (left + x) % width] = 1;
        }
    }

    /// `oldest` is how many rounds a cell can live.
    fn round(&mut self, oldest: u16) {
        let (width, height) = self.size;
        let old = self.age.clone();
        for row in 0..height {
            for column in 0..width {
                let mut around = 0;
                for (dy, dx) in [
                    (height - 1, width - 1),
                    (height - 1, 0),
                    (height - 1, 1),
                    (0, width - 1),
                    (0, 1),
                    (1, width - 1),
                    (1, 0),
                    (1, 1),
                ] {
                    let near = (row + dy) % height * width + (column + dx) % width;
                    around += usize::from(old[near] > 0);
                }
                let here = row * width + column;
                self.age[here] = match (old[here], around) {
                    (0, 3) => 1,
                    (age @ 1.., 2 | 3) if age < oldest => age.saturating_add(1),
                    _ => 0,
                };
                if old[here] > 0 {
                    self.ghost[here] = 1.0;
                }
            }
        }
    }
}

impl Scene for Life {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let sound = tick.sound;
        let (width, height) = (canvas.width(), canvas.height());
        if self.size != (width, height) {
            self.size = (width, height);
            self.age = vec![0; width * height];
            self.ghost = vec![0.0; width * height];
            for _ in 0..width * height / 90 + 1 {
                self.plant();
            }
        }
        if sound.hit {
            let usual = width * height / 700 + 1;
            for _ in 0..(usual as f32 * sound.beat).round() as usize {
                self.plant();
            }
        }
        // Left alone, a field settles into a few still lives.
        let alive = self.age.iter().filter(|age| **age > 0).count();
        for _ in 0..(width * height / 14).saturating_sub(alive).div_ceil(40) {
            self.plant();
        }
        self.due += tick.dt * (5.0 + 16.0 * sound.level);
        // With sound, nothing may settle. Only what moves is always young.
        let oldest = if sound.level > 0.03 { 9 } else { u16::MAX };
        while self.due >= 1.0 {
            self.due -= 1.0;
            self.round(oldest);
        }
        let fade = (-tick.dt * 1.1).exp();
        for row in 0..height {
            for column in 0..width {
                let here = row * width + column;
                self.ghost[here] *= fade;
                let note = sound.at(column as f32 / width as f32);
                let (light, ink) = match self.age[here] {
                    0 if self.ghost[here] > 0.12 => (
                        self.ghost[here] * 0.5,
                        if self.ghost[here] > 0.5 { b':' } else { b'.' },
                    ),
                    0 => continue,
                    1..3 => (0.8 + 0.2 * sound.beat, b'@'),
                    3..12 => (0.65 + 0.3 * note + 0.2 * sound.bass, b'O'),
                    _ => (0.4 + 0.6 * note + 0.2 * sound.bass, b'o'),
                };
                let hue = f32::from(self.age[here].min(60)) / 80.0;
                canvas.set(column as f32, row as f32, 0.0, light, hue, ink);
            }
        }
    }
}
