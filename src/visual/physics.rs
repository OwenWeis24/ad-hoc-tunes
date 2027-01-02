//! Scenes that follow a law of physics, from atoms to galaxies.

use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

use super::shapes::{Turn, V3, see};
use super::waves::ease;
use super::{Canvas, Dice, Scene, Tick, noise, quick};

/// How much `flow` went by since the last picture.
fn passed(tick: &Tick<'_>, last: &mut Option<f64>) -> f32 {
    let before = last.replace(tick.flow).unwrap_or(tick.flow);
    (tick.flow - before).clamp(0.0, 0.5) as f32
}

/// A black hole that does not turn, and the glowing disc around it, as light
/// shows them that takes the bent ways of general relativity (Schwarzschild).
/// The far side of the disc is seen above and below the hole.
///
/// Lengths are in units of the mass: the horizon is at 2, and light can circle
/// the hole at 3.
pub struct BlackHole {
    /// For every distance at which a ray passes by, and for every angle around
    /// the hole, one over the distance to the hole. Zero and less is far away.
    rays: Vec<f32>,
    /// By how much each ray is turned aside in the end.
    bent: Vec<f32>,
}

impl BlackHole {
    const WAYS: usize = 512;
    const ANGLES: usize = 192;
    const WIDEST: f32 = 24.0;
    const FURTHEST: f32 = 3.0 * PI;
    /// Rays that pass closer than this fall in: the root of 27.
    const CAPTURE: f32 = 5.196_152;
    const INNER: f32 = 5.0;
    const OUTER: f32 = 15.5;
    const RINGS: usize = 22;

    /// Follows the light: the second derivative of one over the distance is
    /// `3 u^2 - u`.
    fn trace(wide: f32, out: &mut [f32]) -> f32 {
        const PARTS: usize = 6;
        let step = Self::FURTHEST / (out.len() - 1) as f32 / PARTS as f32;
        let (mut u, mut slope) = (0.0f32, 1.0 / wide);
        let mut left = None;
        let pull = |u: f32| 3.0 * u * u - u;
        for (n, out) in out.iter_mut().enumerate() {
            *out = u;
            for part in 0..PARTS {
                if u > 0.6 {
                    // Inside the horizon, nothing matters any more.
                    (u, slope) = (1.0, 0.0);
                    continue;
                }
                if u < 0.0 {
                    // It got away.
                    u = -1.0;
                    continue;
                }
                let half = slope + pull(u) * step / 2.0;
                let next = u + half * step;
                slope = half + pull(next) * step / 2.0;
                if next < 0.0 {
                    let done = (n * PARTS + part) as f32 + u / (u - next);
                    left = left.or(Some(done * step));
                }
                u = next;
            }
        }
        left.map_or(0.0, |angle| angle - PI)
    }

    fn way(place: usize) -> f32 {
        Self::WIDEST * (place as f32 + 0.5) / Self::WAYS as f32
    }

    /// One over the distance to the hole, `angle` around it from the viewer.
    fn at(&self, wide: f32, angle: f32) -> f32 {
        if wide >= Self::WIDEST {
            return angle.sin() / wide;
        }
        let way = (wide / Self::WIDEST * Self::WAYS as f32) as usize;
        let place = angle / Self::FURTHEST * (Self::ANGLES - 1) as f32;
        let (low, part) = (place as usize, place.fract());
        let row = &self.rays[way.min(Self::WAYS - 1) * Self::ANGLES..][..Self::ANGLES];
        let (a, b) = (
            row[low.min(Self::ANGLES - 1)],
            row[(low + 1).min(Self::ANGLES - 1)],
        );
        // Nothing lies between a place and no place.
        if a < 0.0 || b < 0.0 {
            return -1.0;
        }
        a + (b - a) * part
    }
}

impl Default for BlackHole {
    fn default() -> Self {
        let mut rays = vec![0.0; Self::WAYS * Self::ANGLES];
        let bent = rays
            .chunks_mut(Self::ANGLES)
            .enumerate()
            .map(|(place, out)| Self::trace(Self::way(place), out))
            .collect();
        Self { rays, bent }
    }
}

impl Scene for BlackHole {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let sound = tick.sound;
        let tilt = 1.36 + 0.11 * tick.turn(0.19).sin();
        let (rise, flat) = tilt.sin_cos();
        let (lean, upright) = (0.22 + 0.12 * tick.turn(0.11).sin()).sin_cos();
        let size = 11.0 - 0.5 * sound.bass - 0.5 * sound.beat;
        // Inner rings are faster, as Kepler found. Each one turns as a whole, so
        // that the pattern is never wound up.
        let rings: [(f32, f32, f32); Self::RINGS + 1] = std::array::from_fn(|n| {
            let place = n as f32 / Self::RINGS as f32;
            let radius = Self::INNER + (Self::OUTER - Self::INNER) * place;
            let turn = tick.turn(f64::from(20.0 * radius.powf(-1.5)));
            (turn, sound.at(place), noise(n, 3) * TAU)
        });
        let (drift, glow) = (tick.turn(0.01) / TAU * 400.0, 1.0 + 0.35 * sound.beat);
        let disc = |radius: f32, x: f32, angle: f32| {
            let place = (radius - Self::INNER) / (Self::OUTER - Self::INNER);
            let at = place * Self::RINGS as f32;
            let (low, part) = (at as usize, at.fract());
            let clouds = |n: usize| {
                let (turn, note, own) = rings[n.min(Self::RINGS)];
                let a = (angle - turn + own) / TAU;
                let cloud = quick::wave(a * 3.0)
                    + quick::wave(a * 7.0 + own)
                    + 0.6 * quick::wave(a * 11.0 - own);
                (0.55 + 0.34 * cloud, note)
            };
            let (a, b) = (clouds(low), clouds(low + 1));
            let (cloud, note) = (a.0 + (b.0 - a.0) * part, a.1 + (b.1 - a.1) * part);
            // What comes towards the viewer is brighter and bluer (Doppler), and
            // light gets tired on its way up from the hole.
            let shift = (1.0 - 3.0 / radius).sqrt() / (1.0 + radius.powf(-1.5) * x * rise);
            let edge = ease(place * 14.0) * ease((1.0 - place) * 3.0);
            let heat = 1.0 - 0.55 * place;
            let light = edge * heat * shift * shift * (0.3 + 0.75 * cloud.max(0.0) + 0.5 * note);
            (
                1.15 * (1.0 - (-light * glow * 1.1).exp()),
                0.5 * place + 0.55 - 0.45 * shift,
            )
        };
        let (this, beam) = (&*self, tick.turn(1.3).sin_cos());
        canvas.shade(tick.stride, |x, y| {
            let (x, y) = (
                (x * upright + y * lean) * size,
                (y * upright - x * lean) * size,
            );
            let wide = quick::length(x, y).max(0.01);
            let (across, up) = (x / wide, y / wide);
            let (mut light, mut hue) = (0.0f32, 0.0);
            // Where the plane of the light meets that of the disc: in front of the
            // hole or behind it, and again after every half turn.
            let first = flat.atan2(-up * rise);
            for (round, share) in [1.0f32, 0.9, 0.8].into_iter().enumerate() {
                let angle = first + round as f32 * PI;
                let near = this.at(wide, angle);
                if near < 0.0 || near > 0.5 {
                    break;
                }
                if near <= 1.0 / Self::OUTER || near >= 1.0 / Self::INNER {
                    continue;
                }
                let (sin, cos) = angle.sin_cos();
                let place = (sin * up * flat - cos * rise).atan2(sin * across);
                let (more, its) = disc(1.0 / near, x, place);
                if more > light {
                    hue = its;
                }
                light += share * more * (1.0 - light).max(0.0);
            }
            // Light that nearly circled the hole makes a thin ring around it.
            let off = (wide - Self::CAPTURE - 0.05) * 9.0;
            let beam = 0.75 + 0.4 * (across * beam.1 + up * beam.0);
            light += beam * (0.5 + 0.5 * sound.bass) / (1.0 + off * off * off * off);
            if wide > Self::CAPTURE && light < 0.3 {
                // Stars behind the hole are seen beside it.
                let bent = if wide < Self::WIDEST {
                    let way = (wide / Self::WIDEST * Self::WAYS as f32) as usize;
                    this.bent[way.min(Self::WAYS - 1)]
                } else {
                    4.0 / wide
                };
                let out = wide - 16.0 * bent;
                let (sx, sy) = (across * out + drift, up * out);
                let (cx, cy) = (quick::floor(sx), quick::floor(sy));
                let seed = (
                    (cx as i32).rem_euclid(400) as usize,
                    (cy as i32 + 900) as usize,
                );
                if noise(seed.0, seed.1) > 0.86 {
                    let middle = |n| 0.3 + 0.4 * noise(seed.0 * 3 + n, seed.1);
                    let away = quick::length(sx - cx - middle(1), sy - cy - middle(2));
                    let star = (1.0 - away * 3.4).max(0.0) * (0.5 + 0.6 * sound.treble);
                    if star > light {
                        (light, hue) = (star, 0.1);
                    }
                }
            }
            (light, hue)
        });
    }
}

/// Many double pendulums that start almost alike. Nobody can tell where they
/// will be after some seconds, because every difference grows: chaos.
#[derive(Default)]
pub struct Pendulums {
    /// Both angles, and how fast they change.
    all: Vec<[f32; 4]>,
    /// Where the lower weights were.
    tips: VecDeque<Vec<(f32, f32)>>,
    last: Option<f64>,
}

impl Pendulums {
    const COUNT: usize = 36;
    const KEPT: usize = 34;
    /// Seconds until they come together again.
    const ROUND: f64 = 16.0;
    const PULL: f32 = 9.0;
    /// Both rods are this long.
    const ROD: f32 = 0.47;

    /// Two equal weights on two equal rods without weight.
    fn change([a, b, va, vb]: [f32; 4]) -> [f32; 4] {
        let pull = Self::PULL / Self::ROD;
        let (sin, cos) = (a - b).sin_cos();
        let under = 3.0 - (2.0 * (a - b)).cos();
        let fast_a = (-3.0 * pull * a.sin()
            - pull * (a - 2.0 * b).sin()
            - 2.0 * sin * (vb * vb + va * va * cos))
            / under;
        let fast_b = 2.0 * sin * (2.0 * va * va + 2.0 * pull * a.cos() + vb * vb * cos) / under;
        [va, vb, fast_a, fast_b]
    }

    /// The energy of motion, and that of height.
    fn energy([a, b, va, vb]: [f32; 4]) -> (f32, f32) {
        let pull = Self::PULL / Self::ROD;
        (
            va * va + vb * vb / 2.0 + va * vb * (a - b).cos(),
            -pull * (2.0 * a.cos() + b.cos()),
        )
    }

    /// One step by the method of Runge and Kutta.
    fn step(now: [f32; 4], dt: f32) -> [f32; 4] {
        let go = |slope: [f32; 4], dt: f32| std::array::from_fn(|n| now[n] + slope[n] * dt);
        let a = Self::change(now);
        let b = Self::change(go(a, dt / 2.0));
        let c = Self::change(go(b, dt / 2.0));
        let d = Self::change(go(c, dt));
        std::array::from_fn(|n| now[n] + (a[n] + 2.0 * (b[n] + c[n]) + d[n]) * dt / 6.0)
    }

    fn start(n: usize) -> [f32; 4] {
        [2.2 + n as f32 * 0.0006, 2.9, 0.0, 0.0]
    }
}

impl Scene for Pendulums {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        const STEP: f32 = 0.008;
        let sound = tick.sound;
        if self.all.is_empty() {
            self.all = (0..Self::COUNT).map(Self::start).collect();
        }
        let time = passed(tick, &mut self.last) * 0.75;
        let steps = (time / STEP).ceil();
        let (still, high) = Self::energy(Self::start(0));
        let total = still + high;
        for now in &mut self.all {
            for _ in 0..steps as usize {
                *now = Self::step(*now, time / steps);
            }
            // Small errors must not add up, so the energy is put right.
            let (moving, high) = Self::energy(*now);
            if moving > 0.5 {
                let wanted = ((total - high).max(0.0) / moving).sqrt();
                let right = 1.0 + (wanted - 1.0).clamp(-0.1, 0.1);
                now[2] *= right;
                now[3] *= right;
            }
        }
        // In the end all follow the first one, and the next round begins alike.
        let round = (tick.time / Self::ROUND).fract() as f32;
        if round > 0.9 {
            let share = 1.0 - (-tick.dt * 5.0).exp();
            let first = self.all[0];
            for (n, now) in self.all.iter_mut().enumerate().skip(1) {
                for (part, (value, goal)) in now.iter_mut().zip(first).enumerate() {
                    let mut way = goal - *value;
                    if part < 2 {
                        // A full turn more or less is the same place.
                        way -= (way / TAU).round() * TAU;
                    }
                    *value += way * share;
                }
                now[0] += n as f32 * 1e-5;
            }
        }
        let rod = Self::ROD * (1.0 + 0.07 * sound.bass);
        let middle = |[a, b, ..]: [f32; 4]| {
            let knee = (rod * a.sin(), 0.06 - rod * a.cos());
            (knee, (knee.0 + rod * b.sin(), knee.1 - rod * b.cos()))
        };
        self.tips
            .push_front(self.all.iter().map(|now| middle(*now).1).collect());
        self.tips.truncate(Self::KEPT);
        let hue = |n: usize| n as f32 / Self::COUNT as f32 * 0.8 + tick.turn(0.2) / TAU;
        for n in 0..Self::COUNT {
            let note = sound.at(n as f32 / Self::COUNT as f32);
            for age in 1..self.tips.len() {
                let (from, to) = (self.tips[age - 1][n], self.tips[age][n]);
                let fade = 1.0 - age as f32 / Self::KEPT as f32;
                let light = fade * (0.3 + 0.65 * note + 0.2 * sound.beat);
                canvas.line(
                    (from.0, from.1, light),
                    (to.0, to.1, light),
                    light,
                    hue(n) - 0.2 * (1.0 - fade),
                    false,
                );
            }
            let (knee, tip) = middle(self.all[n]);
            let light = 0.22 + 0.3 * note;
            canvas.line((0.0, 0.06, 1.0), (knee.0, knee.1, 1.0), light, hue(n), true);
            canvas.line(
                (knee.0, knee.1, 1.1),
                (tip.0, tip.1, 1.1),
                light + 0.15,
                hue(n),
                true,
            );
        }
        // The spectrum runs around them.
        let marks = (canvas.unit() * 5.0) as usize;
        let spin = tick.turn(0.5);
        for mark in 0..marks {
            let place = mark as f32 / marks as f32;
            let note = sound.around(place);
            let (sin, cos) = (place * TAU + PI).sin_cos();
            let dash = 0.5 + 0.5 * (place * TAU * 12.0 + spin * 6.0).sin();
            let light = 0.12 + 0.4 * dash + 0.5 * note;
            for step in 0..=(note * 0.09 * canvas.unit()) as usize {
                let radius = 0.985 - step as f32 / canvas.unit().max(1.0);
                let (column, row) = canvas.place(radius * sin, radius * cos);
                canvas.set(column, row, 0.01, light, place * 2.0 + spin / TAU, 0);
            }
        }
        for (n, now) in self.all.iter().enumerate() {
            let (knee, tip) = middle(*now);
            for ((x, y), size) in [(knee, 0.018), (tip, 0.03 + 0.02 * sound.beat)] {
                let wide = (size * canvas.unit()) as i32;
                let (column, row) = canvas.place(x, y);
                for across in -wide..=wide {
                    for down in -wide..=wide {
                        if across * across + down * down <= wide * wide {
                            let (column, row) = (column + across as f32, row + down as f32);
                            canvas.set(column, row, 2.0, 1.0, hue(n), b'O');
                        }
                    }
                }
            }
        }
    }
}

struct Star {
    place: V3,
    speed: V3,
    /// Seconds of `flow`.
    age: f32,
    life: f32,
    /// The distance from its own core at birth.
    birth: f32,
    core: usize,
}

/// Two galaxies on a narrow orbit. Each time they pass, their gravity pulls out
/// bridges and tails of stars (Toomre and Toomre, 1972). The stars feel both
/// cores but not each other.
pub struct Galaxies {
    stars: Vec<Star>,
    last: Option<f64>,
    dice: Dice,
}

impl Default for Galaxies {
    fn default() -> Self {
        Self {
            stars: Vec::new(),
            last: None,
            dice: Dice::new(1972),
        }
    }
}

impl Galaxies {
    /// Angle per second of `flow`, half the length and the shape of the orbit.
    const PACE: f64 = 0.42;
    const ORBIT: f32 = 0.72;
    const NARROW: f32 = 0.55;
    /// Shares of the mass.
    const MASS: [f32; 2] = [0.6, 0.4];
    /// Within this distance, a core is not a point any more.
    const SOFT: f32 = 0.07;
    /// The two directions in the disc of each galaxy.
    const DISCS: [[V3; 2]; 2] = [
        [[1.0, 0.0, 0.0], [0.0, 0.94, 0.34]],
        [[0.77, 0.0, 0.64], [-0.32, 0.87, 0.38]],
    ];

    /// The gravity of both together, by Kepler's third law.
    fn pull() -> f32 {
        (Self::PACE * Self::PACE) as f32 * Self::ORBIT.powi(3)
    }

    /// Where both cores are and how they move, at an angle of an even orbit.
    fn cores(mean: f32) -> [(V3, V3); 2] {
        let narrow = Self::NARROW;
        let mut angle = mean + narrow * mean.sin();
        for _ in 0..6 {
            angle -= (angle - narrow * angle.sin() - mean) / (1.0 - narrow * angle.cos());
        }
        let (sin, cos) = angle.sin_cos();
        let round = (1.0 - narrow * narrow).sqrt();
        let pace = Self::PACE as f32 / (1.0 - narrow * cos) * Self::ORBIT;
        let between = [Self::ORBIT * (cos - narrow), Self::ORBIT * round * sin, 0.0];
        let speed = [-pace * sin, pace * round * cos, 0.0];
        [-Self::MASS[1], Self::MASS[0]]
            .map(|share| (between.map(|x| x * share), speed.map(|x| x * share)))
    }

    fn born(star: &mut Star, cores: &[(V3, V3); 2], dice: &mut Dice) {
        let (place, speed) = cores[star.core];
        let most = [0.42, 0.32][star.core];
        // Arms, which are soon wound up by the turning disc.
        let birth = 0.03 + most * dice.roll().powf(0.75);
        let arm = (dice.below(2) as f32 * PI) + 5.0 * birth / most + 0.9 * (dice.roll() - 0.5);
        let (sin, cos) = arm.sin_cos();
        let mass = Self::pull() * Self::MASS[star.core];
        let fast =
            (mass * birth * birth / (birth * birth + Self::SOFT * Self::SOFT).powf(1.5)).sqrt();
        let [a, b] = Self::DISCS[star.core];
        let thick = [0.0, 0.0, 0.03 * (dice.roll() - 0.5)];
        star.place =
            std::array::from_fn(|i| place[i] + birth * (cos * a[i] + sin * b[i]) + thick[i]);
        star.speed = std::array::from_fn(|i| speed[i] + fast * (cos * b[i] - sin * a[i]));
        (star.birth, star.age) = (birth / most, 0.0);
        star.life = 7.0 + 12.0 * dice.roll();
    }

    fn go(&mut self, flow: f64, time: f32) {
        const STEP: f32 = 0.03;
        let steps = (time / STEP).ceil();
        let dt = time / steps;
        let pull = Self::pull();
        for step in 0..steps as usize {
            let now = flow - f64::from(time - dt * (step + 1) as f32);
            let mean = (now * Self::PACE).rem_euclid(f64::from(TAU)) as f32;
            let cores = Self::cores(mean);
            for star in &mut self.stars {
                star.age += dt;
                if star.age > star.life {
                    Self::born(star, &cores, &mut self.dice);
                    continue;
                }
                let mut force = [0.0; 3];
                for ((core, _), share) in cores.iter().zip(Self::MASS) {
                    let way: V3 = std::array::from_fn(|i| core[i] - star.place[i]);
                    let far = way.iter().map(|x| x * x).sum::<f32>() + Self::SOFT * Self::SOFT;
                    let strength = pull * share / (far * far.sqrt());
                    for (force, way) in force.iter_mut().zip(way) {
                        *force += way * strength;
                    }
                }
                for i in 0..3 {
                    star.speed[i] += force[i] * dt;
                    star.place[i] += star.speed[i] * dt;
                }
            }
        }
    }
}

impl Scene for Galaxies {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let count = if canvas.sparse { 2200 } else { 5200 };
        let sound = tick.sound;
        if self.stars.len() != count {
            let cores = Self::cores(tick.turn(Self::PACE));
            let dice = &mut self.dice;
            self.stars = (0..count)
                .map(|n| {
                    let mut star = Star {
                        place: [0.0; 3],
                        speed: [0.0; 3],
                        age: 0.0,
                        life: 0.0,
                        birth: 0.0,
                        core: usize::from(n % 5 >= 3),
                    };
                    Self::born(&mut star, &cores, dice);
                    // Not all at once, now and later.
                    star.age = star.life * (0.1 + 0.9 * dice.roll());
                    star
                })
                .collect();
        }
        let time = passed(tick, &mut self.last);
        if time > 0.0 {
            self.go(tick.flow, time);
        }
        let turn = Turn::new(0.75 + 0.35 * tick.turn(0.13).sin(), tick.turn(0.16));
        let size = 1.5 + 0.08 * sound.bass;
        // A wave of light runs out through the discs with every beat.
        let wave = 1.0 - sound.beat;
        for star in &self.stars {
            let (x, y, near) = see(turn.apply(star.place.map(|part| part * size)));
            let fade = (star.age * 1.5)
                .min((star.life - star.age) * 0.7)
                .clamp(0.0, 1.0);
            let note = sound.at(star.birth);
            let ring = (1.0 - (star.birth - wave).abs() * 5.0).max(0.0) * sound.beat;
            let light = fade * near * (0.3 + 0.5 * note + 0.5 * ring) * canvas.dust();
            let hue = [0.02, 0.48][star.core] + 0.25 * star.birth;
            canvas.glow(x, y, light, hue);
        }
        for (core, (place, _)) in Self::cores(tick.turn(Self::PACE)).into_iter().enumerate() {
            let (x, y, _) = see(turn.apply(place.map(|part| part * size)));
            let (column, row) = canvas.place(x, y);
            let wide = (0.085 + 0.04 * sound.bass + 0.03 * sound.beat) * Self::MASS[core] * 2.0;
            let unit = canvas.unit().max(1.0);
            let (tall, reach) = (canvas.tall(), (wide * unit).ceil() as i32);
            for down in -reach..=reach {
                let across = (reach as f32 * tall) as i32;
                for right in -across..=across {
                    let away = quick::length(right as f32 / tall, down as f32) / (wide * unit);
                    let light = ease(1.0 - away);
                    let at = canvas.place(0.0, 0.0);
                    let (x, y) = (
                        (column + right as f32 - at.0) / (unit * tall),
                        (at.1 - row - down as f32) / unit,
                    );
                    canvas.glow(x, y, light, [0.02, 0.48][core]);
                }
            }
        }
    }
}

/// The electron of a hydrogen atom: points where it could be found. Each one
/// walks at random and prefers places where the square of the wave function is
/// large (Metropolis), so the cloud always has its true shape, also on the way
/// from one orbital to the next.
pub struct Hydrogen {
    points: Vec<V3>,
    /// Makes all orbitals equally strong.
    even: [f32; ORBITALS.len()],
    dice: Dice,
}

/// An orbital as it is known, without its constant factor, and how many of its
/// units fit into one of the picture.
struct Orbital {
    wave: fn(V3, f32) -> f32,
    size: f32,
}

const ORBITALS: [Orbital; 7] = [
    // 3d, z squared
    Orbital {
        wave: |[_, _, z], r| (3.0 * z * z - r * r) * (-r / 3.0).exp(),
        size: 17.0,
    },
    // 4f, xyz
    Orbital {
        wave: |[x, y, z], r| x * y * z * (-r / 4.0).exp(),
        size: 24.0,
    },
    // 3p
    Orbital {
        wave: |[_, _, z], r| z * (6.0 - r) * (-r / 3.0).exp(),
        size: 19.0,
    },
    // 3d, xy
    Orbital {
        wave: |[x, y, _], r| x * y * (-r / 3.0).exp(),
        size: 17.0,
    },
    // 4f, z cubed
    Orbital {
        wave: |[_, _, z], r| z * (5.0 * z * z - 3.0 * r * r) * (-r / 4.0).exp(),
        size: 26.0,
    },
    // 4d, x squared less y squared
    Orbital {
        wave: |[x, y, _], r| (x * x - y * y) * (12.0 - r) * (-r / 4.0).exp(),
        size: 29.0,
    },
    // 4f, x cubed
    Orbital {
        wave: |[x, y, _], r| x * (x * x - 3.0 * y * y) * (-r / 4.0).exp(),
        size: 24.0,
    },
];

/// Two orbitals at once, whose waves beat against each other.
struct State {
    parts: [(usize, f32); 2],
    /// The cosine of the angle between them.
    beat: f32,
}

impl Hydrogen {
    const STAY: f64 = 9.0;

    fn wave(&self, orbital: usize, place: V3) -> f32 {
        let place = place.map(|part| part * ORBITALS[orbital].size);
        let r = place.iter().map(|part| part * part).sum::<f32>().sqrt();
        (ORBITALS[orbital].wave)(place, r) * self.even[orbital]
    }

    /// How likely the electron is at a place, and the sign of its wave there.
    fn likely(&self, state: &State, place: V3) -> (f32, f32) {
        let [(one, a), (two, b)] = state.parts;
        let (a, b) = (a * self.wave(one, place), b * self.wave(two, place));
        (a * a + b * b + 2.0 * a * b * state.beat, a + b * state.beat)
    }
}

impl Default for Hydrogen {
    fn default() -> Self {
        const SIDE: i32 = 12;
        let mut new = Self {
            points: Vec::new(),
            even: [1.0; ORBITALS.len()],
            dice: Dice::new(1926),
        };
        for orbital in 0..ORBITALS.len() {
            let mut sum = 0.0;
            for n in 0..(2 * SIDE).pow(3) {
                let part = |n: i32| ((n % (2 * SIDE) - SIDE) as f32 + 0.5) / SIDE as f32 * 1.4;
                let place = [part(n), part(n / (2 * SIDE)), part(n / (2 * SIDE).pow(2))];
                sum += new.wave(orbital, place).powi(2);
            }
            new.even[orbital] = (sum / (2 * SIDE).pow(3) as f32).sqrt().recip();
        }
        new
    }
}

impl Scene for Hydrogen {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let count = if canvas.sparse { 3500 } else { 8000 };
        let sound = tick.sound;
        let index = tick.turn_of(ORBITALS.len(), Self::STAY);
        let part = (tick.time / Self::STAY).fract() as f32;
        // Bass lifts the electron a little towards the next orbital.
        let mix = (ease(part * 3.0 - 2.0) + 0.16 * sound.bass * (1.0 - part)).min(1.0);
        let (two, one) = (mix * PI / 2.0).sin_cos();
        let state = State {
            parts: [(index, one), ((index + 1) % ORBITALS.len(), two)],
            beat: tick.turn(2.2).cos(),
        };
        let fresh = self.points.len() != count;
        if fresh {
            let dice = &mut self.dice;
            self.points
                .resize_with(count, || std::array::from_fn(|_| (dice.roll() - 0.5) * 1.4));
        }
        let rounds = if fresh { 40 } else { 1 };
        let share = if fresh {
            1.0
        } else {
            tick.dt * (9.0 + 8.0 * sound.level + 5.0 * sound.rush)
        };
        let turn = Turn::new(tick.turn(0.31) + 0.5, tick.turn(0.45));
        let size = 1.0 + 0.1 * sound.bass + 0.07 * sound.beat;
        for n in 0..count {
            let mut place = self.points[n];
            let mut here = self.likely(&state, place);
            for _ in 0..rounds {
                if self.dice.roll() >= share {
                    continue;
                }
                // At first from anywhere, and later only from nearby.
                let next = if fresh {
                    place.map(|_| (self.dice.roll() - 0.5) * 2.6)
                } else {
                    place.map(|part| part + (self.dice.roll() - 0.5) * 0.28)
                };
                let there = self.likely(&state, next);
                if there.0 >= here.0 * self.dice.roll() {
                    (place, here) = (next, there);
                }
            }
            self.points[n] = place;
            let (x, y, near) = see(turn.apply(place.map(|part| part * size)));
            let far = place.iter().map(|part| part * part).sum::<f32>().sqrt();
            let light =
                near.powi(3) * (0.17 + 0.38 * sound.at(far) + 0.1 * sound.beat) * canvas.dust();
            // Both signs of the wave have their own colour.
            let hue = if here.1 > 0.0 { 0.0 } else { 0.5 };
            canvas.glow(x, y, light, hue + 0.12 * far);
        }
        let (column, row) = canvas.place(0.0, 0.0);
        canvas.set(column, row, 9.0, 1.0, 0.25, b'@');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_is_bent_as_einstein_found() {
        let hole = BlackHole::default();
        for (place, bent) in hole.bent.iter().enumerate() {
            let wide = BlackHole::way(place);
            let row = &hole.rays[place * BlackHole::ANGLES..][..BlackHole::ANGLES];
            let falls = row.iter().any(|u| *u > 0.5);
            assert_eq!(falls, wide < BlackHole::CAPTURE, "{wide}");
            if wide > 15.0 {
                // The first two terms of the series for weak bending.
                let exact = 4.0 / wide + 15.0 * PI / 4.0 / (wide * wide);
                assert!(
                    (bent - exact).abs() < 0.12 * exact,
                    "{wide}: {bent} {exact}"
                );
            }
        }
    }

    #[test]
    fn a_pendulum_keeps_its_energy_and_small_differences_grow() {
        let (mut one, mut two) = (Pendulums::start(0), Pendulums::start(1));
        let total = |now| {
            let (moving, high) = Pendulums::energy(now);
            moving + high
        };
        let before = total(one);
        let mut apart = 0.0f32;
        for _ in 0..2000 {
            one = Pendulums::step(one, 0.008);
            two = Pendulums::step(two, 0.008);
            apart = apart.max((one[1] - two[1]).abs());
        }
        assert!((total(one) - before).abs() < 0.02 * before.abs());
        assert!(apart > 1.0, "{apart}");
    }

    #[test]
    fn the_cores_move_as_fast_as_their_places_change() {
        const STEP: f32 = 1e-3;
        for n in 0..60 {
            let mean = n as f32 / 60.0 * TAU;
            let (a, b) = (Galaxies::cores(mean), Galaxies::cores(mean + STEP));
            for core in 0..2 {
                for axis in 0..2 {
                    let moved = (b[core].0[axis] - a[core].0[axis]) / STEP;
                    let speed = a[core].1[axis] / Galaxies::PACE as f32;
                    assert!((moved - speed).abs() < 0.02, "{moved} {speed}");
                }
            }
        }
    }

    #[test]
    fn the_cloud_of_the_electron_has_the_shape_of_its_orbital() {
        let sound = super::super::Sound::default();
        let mut atom = Hydrogen::default();
        let tick = Tick {
            sound: &sound,
            dt: 0.03,
            time: 0.0,
            flow: 0.0,
            stride: 1,
        };
        let mut canvas = Canvas::new(60, 20);
        for _ in 0..40 {
            atom.draw(&mut canvas, &tick);
        }
        // For 3d z squared, the mean of the squared cosine is 11/21.
        let share = |p: &V3| p[2] * p[2] / p.iter().map(|x| x * x).sum::<f32>();
        let mean = atom.points.iter().map(share).sum::<f32>() / atom.points.len() as f32;
        assert!((mean - 11.0 / 21.0).abs() < 0.03, "{mean}");
    }
}
