//! Scenes of water and of other things that swing in waves.

use std::f32::consts::{PI, TAU};

use super::shapes::{Turn, V3, see};
use super::{Canvas, Dice, Scene, Tick, noise, quick};

/// From 0.0 to 1.0 without a corner at either end.
pub fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Random hills between 0.0 and 1.0, which repeat after 256 in both directions.
fn hills(x: f32, y: f32) -> f32 {
    let (left, low) = (quick::floor(x), quick::floor(y));
    let (px, py) = (ease(x - left), ease(y - low));
    let at = |dx: i32, dy: i32| {
        let wrap = |whole: f32, more: i32| ((whole as i32 + more) & 255) as usize;
        noise(wrap(left, dx), wrap(low, dy))
    };
    let (near, far) = (
        at(0, 0) + (at(1, 0) - at(0, 0)) * px,
        at(0, 1) + (at(1, 1) - at(0, 1)) * px,
    );
    near + (far - near) * py
}

/// How far to walk over `hills`. It starts over where they repeat.
fn walk(tick: &Tick<'_>, rate: f64) -> f32 {
    (tick.flow * rate).rem_euclid(256.0) as f32
}

/// How many units it is from the middle to the left and right edges.
fn half_width(canvas: &Canvas) -> f32 {
    canvas.width() as f32 / (2.0 * canvas.unit().max(0.25) * canvas.tall())
}

/// A wave that breaks along its crest, and someone who rides it.
///
/// Its cross-section is part of an ellipse: from the trough up the face, over the
/// top and down with the lip. How much of it there is depends on the place along
/// the crest, so one end has closed already and the other is only a hill yet.
pub struct Surf;

/// What the wave looks like in one picture.
struct Breaker<'a> {
    tick: &'a Tick<'a>,
    /// Where along the crest the lip is half way down.
    edge: f32,
    height: f32,
    swell: f32,
    turn: Turn,
}

impl Breaker<'_> {
    const TROUGH: f32 = -0.72;

    /// How far around the ellipse the water reaches.
    fn reach(&self, x: f32) -> f32 {
        1.45 + 3.75 * ease((self.edge - x) / 1.9 + 0.5)
    }

    /// Half the height of the wave.
    fn size(&self, x: f32) -> f32 {
        let shoulder = 1.0 - 0.3 * ease((x - self.edge) / 2.6);
        let notes = self.tick.sound.around(x * 0.22 + 0.1);
        self.height * shoulder * (1.0 + 0.16 * notes) + 0.03 * (x * 2.3 + self.swell).sin()
    }

    /// A place on the water, by the angle around the ellipse. Below zero, it is
    /// the flat water in front, by its distance.
    fn place(&self, x: f32, size: f32, angle: f32) -> V3 {
        if angle < 0.0 {
            let ripple = 0.02 * (angle * 9.0 + x * 1.5 + self.swell * 3.0).sin();
            return [x, Self::TROUGH + ripple, angle];
        }
        let (sin, cos) = angle.sin_cos();
        [x, Self::TROUGH + size * (1.0 - cos), size * 1.15 * sin]
    }

    fn see(&self, place: V3) -> (f32, f32, f32) {
        see(self.turn.apply(place))
    }
}

impl Surf {
    fn sky(canvas: &mut Canvas, tick: &Tick<'_>, half: f32) {
        let sound = tick.sound;
        let (drift, sink) = (walk(tick, 0.25), walk(tick, 0.5));
        let sun = (0.5 * half, 0.34);
        let radius = 0.5 + 0.05 * sound.bass + 0.04 * sound.beat;
        canvas.shade(tick.stride, |x, y| {
            let (dx, dy) = (x - sun.0, y - sun.1);
            let away = quick::length(dx, dy);
            if away < radius {
                // Bars that sink through the sun and get wider on their way.
                let down = 0.5 - dy / radius / 2.0;
                let bar = quick::part(down * 6.0 - sink);
                if bar < down * 0.75 - 0.15 {
                    return (0.0, 0.0);
                }
                return (0.7 + 0.3 * (1.0 - down) * (1.0 - bar), 0.36 + 0.2 * down);
            }
            let cloud = hills(x * 1.6 + drift, y * 7.0 + 40.0) - 0.5;
            let shine = 0.3 * (1.0 - (away - radius) * 2.2).max(0.0) * (0.5 + cloud);
            (shine + 0.55 * (cloud - 0.06).max(0.0), 0.5 + 0.2 * y)
        });
    }

    fn water(canvas: &mut Canvas, wave: &Breaker<'_>, half: f32) {
        /// How much flat water there is in front of the wave.
        const FRONT: f32 = 2.6;
        let sound = wave.tick.sound;
        // Large windows get larger points instead of more of them.
        let most = (54.0 / wave.tick.stride as f32).max(4.0);
        let fine = canvas.unit().clamp(4.0, most);
        let grain = (canvas.unit() / fine).ceil();
        let (left, right) = (-2.3 * half - 0.6, 1.5 * half + 0.5);
        let columns = ((right - left) * fine * canvas.tall() * 1.05).min(900.0) as usize;
        let rise = (fine * 4.2) as usize;
        let front = (fine * 1.6) as usize;
        let (climb, along) = (walk(wave.tick, 1.5), walk(wave.tick, 0.8));
        for column in 0..columns {
            let x = left + (right - left) * column as f32 / columns as f32;
            let (size, reach) = (wave.size(x), wave.reach(x));
            let broken = ease((reach - 3.6) / 1.6);
            let note = sound.around(x * 0.3);
            for n in 0..front + rise {
                // Close to the viewer, points are further apart.
                let angle = if n < front {
                    -FRONT * (1.0 - n as f32 / front as f32).powf(1.5)
                } else {
                    reach * (n - front) as f32 / rise as f32
                };
                let (sx, sy, near) = wave.see(wave.place(x, size, angle));
                let (column, row) = canvas.place(sx, sy);
                if canvas.hides(column, row, near) {
                    continue;
                }
                let (light, hue) = if angle < 0.0 {
                    let streak = hills((x + along) * 3.0, angle * 9.0 - climb);
                    // What fell down lies on the water as foam.
                    let foam = broken
                        * ease(1.3 + angle * 0.8)
                        * hills(x * 9.0 + along, angle * 8.0 - climb);
                    (
                        0.08 + 0.4 * (streak - 0.35).max(0.0) + 0.9 * foam,
                        0.02 + 0.1 * streak,
                    )
                } else {
                    // Water is drawn up the face in threads.
                    let thread = hills((x + along) * 9.0 + angle * 1.6, angle * 1.1 - climb);
                    let thread = ((thread - 0.3) * 1.6).max(0.0);
                    let up = angle / PI;
                    let tip = ease(1.0 - (reach - angle) * 2.6);
                    let foam = hills(x * 14.0 + along * 2.0, angle * 9.0 - climb * 2.0);
                    // The sun shines through the thin water at the top, and the
                    // tube below is dark. Outside, the falling lip is bright.
                    let thin = ease(up * 1.5 - 0.35);
                    let lip = ease((up - 1.0) * 5.0);
                    let light = 0.05
                        + 0.26 * thin
                        + 0.2 * lip
                        + (0.16 + 0.34 * thin + 0.3 * note) * thread
                        + tip * (0.1 + (0.55 + 0.35 * broken) * foam);
                    let hue = 0.04 + 0.3 * thin * (1.0 - lip) + 0.1 * thread - 0.1 * tip;
                    (light, hue.max(0.0))
                };
                let size = (grain * near).ceil().max(1.0) as usize;
                for down in 0..size {
                    for across in 0..size {
                        let (column, row) = (column + across as f32, row + down as f32);
                        canvas.set(column, row, near, light, hue, 0);
                    }
                }
            }
        }
    }

    /// Drops thrown up where the lip hits the water, and blown off the crest.
    fn spray(canvas: &mut Canvas, wave: &Breaker<'_>) {
        let sound = wave.tick.sound;
        let drops = if canvas.sparse { 250 } else { 600 };
        let time = wave.tick.flow * 0.8;
        for drop in 0..drops {
            let cycle = time + f64::from(noise(drop, 1));
            let (round, age) = (cycle as usize & 0xffff, cycle.fract() as f32);
            let random = |n: usize| noise(drop * 8 + n, round);
            let falls = drop % 3 != 0;
            let x = if falls {
                wave.edge - 0.55 - 2.6 * random(2)
            } else {
                wave.edge + 1.0 - 3.0 * random(2)
            };
            let size = wave.size(x);
            let force = 0.5 + 0.7 * sound.beat + 0.35 * sound.bass + 0.3 * sound.level;
            let place = if falls {
                let throw = (0.5 + random(3)) * force * 2.2;
                [
                    x + (random(4) - 0.3) * age,
                    Breaker::TROUGH + throw * age - 2.0 * age * age,
                    -size * 1.1 - (random(5) - 0.2) * age,
                ]
            } else {
                let throw = (0.3 + random(3)) * force;
                [
                    x - 0.4 * age,
                    Breaker::TROUGH + size * 2.0 + throw * age - 0.5 * age * age,
                    (random(4) - 0.5) * 0.3 + 0.5 * age,
                ]
            };
            if place[1] < Breaker::TROUGH {
                continue;
            }
            let (sx, sy, near) = wave.see(place);
            let (column, row) = canvas.place(sx, sy);
            let light = (1.0 - age) * (0.5 + 0.5 * random(6));
            canvas.set(column, row, near + 0.02, light, 0.05, 0);
        }
    }

    fn surfer(canvas: &mut Canvas, wave: &Breaker<'_>) {
        /// Nearer than all water.
        const TOP: f32 = 50.0;
        let tick = wave.tick;
        // Up and down the face, and back and forth in front of the lip.
        let ride = |ago: f32| {
            let carve = tick.turn(0.9) - ago;
            (
                wave.edge + 0.72 + 0.16 * (carve * 0.5).sin() - ago * 0.55,
                0.78 + 0.34 * carve.sin(),
            )
        };
        let seen = |ago: f32| {
            let (x, angle) = ride(ago);
            wave.see(wave.place(x, wave.size(x), angle))
        };
        // The track that the board leaves.
        let mut last = seen(0.0);
        for step in 1..26 {
            let ago = step as f32 * 0.07;
            let here = seen(ago);
            let light = 1.0 - ago / 2.0;
            canvas.line(
                (last.0, last.1, last.2 + 0.05),
                (here.0, here.1, here.2 + 0.05),
                light,
                0.0,
                false,
            );
            last = here;
        }
        let (x, y, near) = seen(0.0);
        let carve = tick.turn(0.9);
        let size = 0.36 * near;
        // The board follows its way, and the rider leans into the curve.
        let (sin, cos) = (0.45 * carve.cos() - 0.1).sin_cos();
        let lean = 0.35 * carve.sin() + 0.12 * tick.sound.beat;
        let crouch = 0.12 * tick.sound.bass + 0.06 * (carve * 2.0).sin();
        let board = |along: f32, up: f32| {
            (
                x + size * (along * cos - up * sin),
                y + size * (along * sin + up * cos),
            )
        };
        let body = |along: f32, up: f32| board(along - lean * up, up * (1.0 - crouch));
        let arm = 0.1 * (carve * 2.0).cos();
        let lines = [
            [board(-0.52, 0.03), board(0.5, 0.03)],
            [board(0.5, 0.03), board(0.64, 0.12)],
            [body(-0.24, 0.06), body(-0.16, 0.3)],
            [body(-0.16, 0.3), body(0.0, 0.48)],
            [body(0.24, 0.06), body(0.2, 0.32)],
            [body(0.2, 0.32), body(0.0, 0.48)],
            [body(0.0, 0.48), body(0.07, 0.84)],
            [body(0.06, 0.78), body(0.44, 0.72 + arm)],
            [body(0.06, 0.78), body(-0.34, 0.8 - arm)],
        ];
        let dot = 1.0 / canvas.unit().max(1.0);
        // Dark water around the rider, so that the shape stands out.
        let thick = (size * canvas.unit() * 0.045).max(0.5);
        let mut draw = |grow: f32, near: f32, light: f32| {
            let wide = (thick + grow).round() as i32;
            for (n, [a, b]) in lines.iter().enumerate() {
                let hue = if n < 2 { 0.5 } else { 0.0 };
                for across in -wide..=wide {
                    for up in -wide..=wide {
                        if across * across + up * up > wide * wide {
                            continue;
                        }
                        let (dx, dy) = (across as f32 * dot, up as f32 * dot);
                        let shift = |p: &(f32, f32)| (p.0 + dx, p.1 + dy, near);
                        canvas.line(shift(a), shift(b), light, hue, false);
                    }
                }
            }
            let head = body(0.1, 0.99);
            let round = (size * 0.1 * canvas.unit()).max(0.5) + grow;
            let wide = round.ceil() as i32;
            for across in -wide..=wide {
                for up in -wide..=wide {
                    if quick::length(across as f32, up as f32) <= round {
                        let (column, row) =
                            canvas.place(head.0 + across as f32 * dot, head.1 + up as f32 * dot);
                        canvas.set(column, row, near, light, 0.0, 0);
                    }
                }
            }
        };
        draw(1.0, TOP, 0.0);
        draw(-0.5, TOP + 1.0, 1.0);
    }
}

impl Scene for Surf {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let half = half_width(canvas).min(4.0);
        let sound = tick.sound;
        let wave = Breaker {
            tick,
            edge: -0.35 + 0.3 * tick.turn(0.17).sin(),
            height: 0.62 + 0.08 * sound.bass + 0.04 * sound.beat,
            swell: tick.turn(1.0),
            turn: Turn::new(-0.16, 0.42 + 0.06 * tick.turn(0.13).sin()),
        };
        Self::sky(canvas, tick, half);
        Self::water(canvas, &wave, half);
        Self::spray(canvas, &wave);
        Self::surfer(canvas, &wave);
    }
}

/// The open sea at night. Every wave has the speed that gravity gives to its
/// length in deep water, and its height from a note: low ones raise the swell and
/// high ones the ripples on it.
#[derive(Default)]
pub struct Ocean {
    /// The sea at every step into the distance, for one column.
    top: Vec<f32>,
}

struct Ripple {
    /// Turns per unit to the right and into the distance.
    across: f32,
    ahead: f32,
    start: f32,
    height: f32,
}

impl Ocean {
    const WAVES: usize = 10;

    fn waves(tick: &Tick<'_>) -> [Ripple; Self::WAVES] {
        std::array::from_fn(|n| {
            let place = n as f32 / (Self::WAVES - 1) as f32;
            let length = 7.5 * 0.68f32.powi(n as i32);
            // They come towards the viewer, each from a slightly other side.
            let side: f32 = [0.1, -0.35, 0.5, -0.6, 0.25, 0.8, -0.9, 0.55, -0.2, 1.0][n];
            let pace = (TAU / length * 1.6).sqrt();
            // The longest ones would hide all others behind them.
            let calm = [0.45, 0.6, 0.8].get(n).copied().unwrap_or(1.0);
            let sound = tick.sound;
            let swell = if n < 3 { 0.6 * sound.bass } else { 0.0 };
            Ripple {
                across: side.sin() / length,
                ahead: side.cos() / length,
                start: tick.turn(f64::from(pace)) / TAU + n as f32 * 0.37,
                height: length * calm * (0.024 + 0.034 * sound.at(place * 0.9) + 0.02 * swell),
            }
        })
    }

    /// The height of the sea, and how steeply it rises to the right and ahead.
    /// Waves shorter than `blur` are left out.
    fn sea(waves: &[Ripple], x: f32, z: f32, blur: f32) -> (f32, f32, f32) {
        let (mut height, mut right, mut ahead) = (0.0, 0.0, 0.0);
        for wave in waves {
            let turn = x * wave.across + z * wave.ahead + wave.start;
            let (sin, cos) = (quick::wave(turn), quick::wave(turn + 0.25));
            let clear = 1.0 / (1.0 + (blur * (wave.across.abs() + wave.ahead)).powi(4) * 40.0);
            // Crests are sharper than troughs.
            let peak = 0.5 + 0.5 * sin;
            height += wave.height * clear * (2.0 * peak * peak - 0.75);
            let slope = wave.height * clear * 2.0 * peak * cos * TAU;
            right += slope * wave.across;
            ahead += slope * wave.ahead;
        }
        (height, right, ahead)
    }
}

impl Scene for Ocean {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        const EYE: f32 = 1.15;
        const NEAR: f32 = 0.7;
        const HORIZON: f32 = 0.22;
        // Each step into the distance is longer than the last by this factor.
        let further = if canvas.is_fine() { 1.028f32 } else { 1.05 };
        let sound = tick.sound;
        let half = half_width(canvas);
        let waves = Self::waves(tick);
        let sway = 0.03 * tick.turn(0.4).sin();
        let moon = (0.28 * half, 0.64);
        let radius = 0.24 + 0.02 * sound.bass + 0.03 * sound.beat;
        let (drift, shimmer) = (walk(tick, 0.2), tick.turn(1.0));
        canvas.shade(tick.stride, |x, y| {
            let away = quick::length(x - moon.0, y - moon.1);
            if away < radius {
                let seas = hills(x * 7.0 + 3.0 * drift, y * 7.0 + 90.0);
                return (1.0 - 0.45 * ease(seas * 1.6 - 0.5), 0.02 + 0.1 * seas);
            }
            let halo = (0.34 + 0.4 * sound.beat) * (1.0 - (away - radius) * 1.7).max(0.0);
            let cloud = hills(x * 1.3 + drift, y * 6.0 + 9.0);
            let light = halo * (0.35 + cloud) + 0.7 * (cloud - 0.66).max(0.0);
            (
                light,
                0.55 + 0.15 * cloud + 0.06 * (shimmer + away * 4.0).sin(),
            )
        });
        // Stars twinkle, each in its own time.
        for star in 0..130 {
            let x = (noise(star, 7) * 2.0 - 1.0) * half;
            let y = HORIZON + 0.1 + noise(star, 8) * (1.0 - HORIZON);
            let phase = tick.turn(1.0 + f64::from(noise(star, 9) > 0.5)) + star as f32;
            let light = 0.4 + 0.3 * phase.sin() + 0.5 * sound.at(noise(star, 10));
            canvas.glow(x, y, light.max(0.1), 0.0);
        }
        let (width, height) = (canvas.width(), canvas.height());
        let stride = tick.stride;
        self.top.clear();
        self.top.resize(width.div_ceil(stride), height as f32);
        let steps = ((60.0f32 / NEAR).ln() / further.ln()) as usize;
        let mut z = NEAR;
        for _ in 0..steps {
            let blur = z * (further - 1.0);
            let fog = (1.0 - z / 60.0).max(0.0);
            for (n, top) in self.top.iter_mut().enumerate() {
                let first = n * stride;
                let x = canvas.point(first, 0).0;
                let (sea, right, ahead) = Self::sea(&waves, x * z * 0.62, z, blur);
                let up = HORIZON + sway * x - (EYE - sea) / z * 1.55;
                let row = canvas.place(0.0, up).1;
                if row >= *top {
                    continue;
                }
                // The face that is turned to the viewer is dark and deep, and
                // the back of a wave mirrors the sky.
                let sky = ease(0.42 - ahead * 2.2);
                // A mirror shows the moon where its slope is right for that.
                let (off, tilt) = ((x - moon.0) * 1.1 + right * 1.3, ahead + 0.06);
                let glitter = 1.0 / (1.0 + off * off * 30.0 + tilt * tilt * 26.0);
                let crest = ease((sea - 0.12) * 3.5) * ease(0.75 - ahead.abs() * 2.5);
                let light = 0.06
                    + 0.35 * right.abs().min(0.5)
                    + (0.25 + 0.75 * fog) * (0.42 * sky + 0.45 * crest)
                    + (0.75 + 0.35 * sound.beat) * glitter;
                let hue = 0.08 + 0.3 * sky + 0.25 * sea + 0.12 * (1.0 - fog) - 0.3 * glitter;
                let (from, to) = (row.max(0.0) as usize, top.ceil() as usize);
                for column in first..(first + stride).min(width) {
                    for row in from..to.min(height) {
                        canvas.set(column as f32, row as f32, 1.0, light, hue, 0);
                    }
                }
                *top = row;
            }
            z *= further;
        }
        // A boat far out, which rides the same waves.
        let (bx, bz) = (-0.45 * half, 6.5);
        let (sea, right, _) = Self::sea(&waves, bx * bz * 0.62, bz, 0.2);
        let y = HORIZON + sway * bx - (EYE - sea) / bz * 1.55;
        let (sin, cos) = (right * 1.6 + 0.08).sin_cos();
        let at = |x: f32, up: f32| (bx + x * cos - up * sin, y + x * sin + up * cos, 2.0);
        let step = 0.7 / canvas.unit().max(1.0);
        for n in 0..(0.3 / step) as usize {
            let up = n as f32 * step;
            // The hull, then the sail in front of the mast and the one behind it.
            if up < 0.035 {
                canvas.line(
                    at(-0.07 - up * 0.6, up),
                    at(0.07 + up * 1.4, up),
                    1.0,
                    0.0,
                    false,
                );
                continue;
            }
            if up < 0.05 {
                continue;
            }
            let part = (0.3 - up) / 0.25;
            let light = 0.5 + 0.4 * part;
            canvas.line(at(-0.085 * part, up), at(-0.008, up), light, 0.5, false);
            canvas.line(
                at(0.012, up),
                at(0.1 * part * part, up),
                light * 0.8,
                0.4,
                false,
            );
        }
    }
}

/// Sand on a square plate that hums. It is thrown off where the plate swings, and
/// gathers along the lines that stay at rest, as Ernst Chladni showed in 1787.
pub struct Chladni {
    sand: Vec<(f32, f32)>,
    dice: Dice,
}

impl Default for Chladni {
    fn default() -> Self {
        Self {
            sand: Vec::new(),
            dice: Dice::new(1787),
        }
    }
}

/// Two notes of the plate, and how much of the second one there is.
struct Hum {
    modes: [(f32, f32, f32); 2],
    part: f32,
}

impl Hum {
    /// How many half waves there are in both directions, and the sign between
    /// the two ways to lay them on the plate.
    const MODES: [(f32, f32, f32); 8] = [
        (2.0, 5.0, 1.0),
        (1.0, 5.0, 1.0),
        (3.0, 5.0, -1.0),
        (2.0, 4.0, 1.0),
        (3.0, 7.0, 1.0),
        (4.0, 5.0, -1.0),
        (4.0, 6.0, 1.0),
        (1.0, 7.0, 1.0),
    ];
    const STAY: f64 = 7.0;

    fn new(tick: &Tick<'_>) -> Self {
        let index = tick.turn_of(Self::MODES.len(), Self::STAY);
        let part = (tick.time / Self::STAY).fract() as f32;
        Self {
            modes: [index, index + 1].map(|n| Self::MODES[n % Self::MODES.len()]),
            part: ease(part * 4.0 - 3.0),
        }
    }

    /// How far the plate swings at a place, and the slope of that. Both sides of
    /// the plate are at -1.0 and 1.0.
    fn at(&self, x: f32, y: f32) -> (f32, f32, f32) {
        let (mut sum, mut right, mut up) = (0.0, 0.0, 0.0);
        let (x, y) = ((x + 1.0) / 4.0, (y + 1.0) / 4.0);
        for ((n, m, sign), share) in self.modes.into_iter().zip([1.0 - self.part, self.part]) {
            if share == 0.0 {
                continue;
            }
            let [nx, my, mx, ny] = [n * x, m * y, m * x, n * y];
            let [cnx, cmy, cmx, cny] = [nx, my, mx, ny].map(|turn| quick::wave(turn + 0.25));
            let [snx, smy, smx, sny] = [nx, my, mx, ny].map(quick::wave);
            sum += share * (cnx * cmy + sign * cmx * cny) / 2.0;
            right -= share * PI / 4.0 * (n * snx * cmy + sign * m * smx * cny);
            up -= share * PI / 4.0 * (m * cnx * smy + sign * n * cmx * sny);
        }
        (sum, right, up)
    }
}

impl Scene for Chladni {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        const GRID: usize = 14;
        let grains = if canvas.sparse { 4000 } else { 9000 };
        let sound = tick.sound;
        let hum = Hum::new(tick);
        let dice = &mut self.dice;
        let fresh = self.sand.len() != grains;
        if fresh {
            self.sand.resize_with(grains, || {
                (dice.roll() * 2.0 - 1.0, dice.roll() * 2.0 - 1.0)
            });
        }
        // So slow that the eye can follow it, unlike a real plate.
        let swing = (0.07 + 0.09 * sound.bass + 0.07 * sound.beat) * tick.turn(5.0).sin();
        let turn = Turn::new(
            -0.95 + 0.15 * tick.turn(0.23).sin(),
            0.3 * tick.turn(0.17).sin(),
        );
        let (sin, cos) = tick.turn(0.22).sin_cos();
        let size = 1.0;
        let plate = |x: f32, y: f32, lift: f32| {
            let (x, z) = (x * cos - y * sin, x * sin + y * cos);
            see(turn.apply([x * size, lift, z * size]))
        };
        // The plate itself, as a net.
        for line in 0..=GRID {
            let fixed = line as f32 / GRID as f32 * 2.0 - 1.0;
            let edge = line == 0 || line == GRID;
            for other in [false, true] {
                let mut last = None;
                for step in 0..=2 * GRID {
                    let free = step as f32 / GRID as f32 - 1.0;
                    let (x, y) = if other { (free, fixed) } else { (fixed, free) };
                    let bend = hum.at(x, y).0;
                    let (sx, sy, near) = plate(x, y, bend * swing);
                    let light = if edge { 0.5 } else { 0.07 + 0.3 * bend.abs() };
                    if let Some(last) = last {
                        canvas.line(last, (sx, sy, near), light, 0.62, false);
                    }
                    last = Some((sx, sy, near));
                }
            }
        }
        let rounds = if fresh { 25 } else { 1 };
        let pull = 1.0 - (-tick.dt * (2.2 + 2.0 * sound.level + 1.5 * sound.rush)).exp();
        let shake = 0.02 + 0.05 * sound.beat + 0.02 * sound.level;
        for (x, y) in &mut self.sand {
            let (mut bend, mut right, mut up) = hum.at(*x, *y);
            for _ in 0..rounds {
                // Towards the nearest place at rest, and a hop in any direction.
                let pull = if fresh { 0.1 } else { pull };
                let steep = (right * right + up * up + 0.6).recip();
                let hop = shake * (0.4 + 2.5 * bend.abs());
                *x += hop * (dice.roll() - 0.5) * 2.0 - pull * bend * right * steep;
                *y += hop * (dice.roll() - 0.5) * 2.0 - pull * bend * up * steep;
                if x.abs() > 1.0 || y.abs() > 1.0 || dice.roll() < 0.002 {
                    (*x, *y) = (dice.roll() * 2.0 - 1.0, dice.roll() * 2.0 - 1.0);
                }
                (bend, right, up) = hum.at(*x, *y);
            }
            let (sx, sy, near) = plate(*x, *y, bend * swing + 0.01);
            let middle = quick::length(*x, *y) / 1.42;
            let note = sound.at(middle);
            let rest = 1.0 - bend.abs().min(1.0);
            let light = (0.16 + 0.3 * note + 0.1 * sound.beat) * rest * near * canvas.dust();
            canvas.glow(sx, sy, light, 0.05 + 0.4 * middle + 0.25 * note);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hills_have_no_seam_where_they_repeat() {
        for n in 0..2000 {
            let (x, y) = (n as f32 * 0.37, n as f32 * 0.11);
            assert!((0.0..=1.0).contains(&hills(x, y)));
            assert!((hills(x, y) - hills(x + 256.0, y - 256.0)).abs() < 1e-2);
            assert!((hills(x, y) - hills(x + 0.01, y)).abs() < 0.03);
        }
    }

    #[test]
    fn the_slope_of_the_plate_and_of_the_sea_fits_their_height() {
        const STEP: f32 = 1e-2;
        let hum = Hum {
            modes: [Hum::MODES[3], Hum::MODES[4]],
            part: 0.3,
        };
        let waves = [Ripple {
            across: 0.1,
            ahead: 0.2,
            start: 0.3,
            height: 0.5,
        }];
        for n in 0..400 {
            let (x, y) = ((n as f32 * 0.7).sin() * 0.9, (n as f32 * 1.3).cos() * 0.9);
            let sea = |x, y| Ocean::sea(&waves, x, y, 0.0);
            for (at, exact) in [
                (
                    &(|x, y| hum.at(x, y)) as &dyn Fn(f32, f32) -> (f32, f32, f32),
                    0.15,
                ),
                (&sea, 0.02),
            ] {
                let (_, right, up) = at(x, y);
                let across = (at(x + STEP, y).0 - at(x - STEP, y).0) / (2.0 * STEP);
                let along = (at(x, y + STEP).0 - at(x, y - STEP).0) / (2.0 * STEP);
                assert!((across - right).abs() < exact, "{across} {right}");
                assert!((along - up).abs() < exact, "{along} {up}");
            }
        }
    }

    #[test]
    fn sand_comes_to_rest_where_the_plate_does() {
        let sound = super::super::Sound::default();
        let mut scene = Chladni::default();
        let mut canvas = Canvas::new(80, 30);
        let tick = Tick {
            sound: &sound,
            dt: 0.03,
            time: 1.0,
            flow: 1.0,
            stride: 1,
        };
        for _ in 0..60 {
            scene.draw(&mut canvas, &tick);
        }
        let hum = Hum::new(&tick);
        let mean = |sand: &[(f32, f32)]| {
            sand.iter()
                .map(|(x, y)| hum.at(*x, *y).0.abs())
                .sum::<f32>()
                / sand.len() as f32
        };
        let mut dice = Dice::new(3);
        let even: Vec<_> = (0..9000)
            .map(|_| (dice.roll() * 2.0 - 1.0, dice.roll() * 2.0 - 1.0))
            .collect();
        let (sand, even) = (mean(&scene.sand), mean(&even));
        assert!(sand < even * 0.3, "{sand} {even}");
    }
}
