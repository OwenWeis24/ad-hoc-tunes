//! Curved surfaces in three dimensions, lit by a lamp over the left shoulder.

use std::f32::consts::{PI, TAU};

use super::{Canvas, Scene, Tick, quick};

pub type V3 = [f32; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn normal(a: V3) -> V3 {
    let length = dot(a, a).sqrt().max(1e-9);
    a.map(|part| part / length)
}

/// Turned about the x axis and then about the y axis.
#[derive(Clone, Copy)]
pub struct Turn {
    x: (f32, f32),
    y: (f32, f32),
}

impl Turn {
    pub fn new(x: f32, y: f32) -> Self {
        Self {
            x: x.sin_cos(),
            y: y.sin_cos(),
        }
    }

    pub fn apply(&self, [x, y, z]: V3) -> V3 {
        let ((sx, cx), (sy, cy)) = (self.x, self.y);
        let (y, z) = (y * cx - z * sx, y * sx + z * cx);
        [x * cy + z * sy, y, z * cy - x * sy]
    }
}

/// The eye is this far from the origin, on the side of negative z.
const EYE: f32 = 4.0;
const LAMP: V3 = [-0.45, 0.65, -0.61];

/// Where the eye sees a point, and how near it is.
pub fn see([x, y, z]: V3) -> (f32, f32, f32) {
    let scale = EYE / (EYE + z).max(0.1);
    (x * scale, y * scale, scale)
}

/// A surface given by a function of two angles, each a full turn.
#[derive(Default)]
struct Surface {
    points: Vec<V3>,
    /// Sine and cosine of the second angle.
    round: Vec<(f32, f32)>,
}

struct Skin {
    /// The hue at a place, both from 0.0 to 1.0.
    hue: fn(f32, f32) -> f32,
    /// Leaves holes to look through.
    lattice: bool,
}

impl Surface {
    /// `shape` takes the first angle and gives a function of the second one, by its
    /// number and its sine and cosine. So what belongs to a whole ring is worked
    /// out once for all of its points.
    fn draw<Ring: Fn(usize, (f32, f32)) -> V3>(
        &mut self,
        canvas: &mut Canvas,
        (us, vs): (usize, usize),
        turn: Turn,
        skin: &Skin,
        shape: impl Fn(f32) -> Ring,
    ) {
        self.points.clear();
        self.round.clear();
        self.round
            .extend((0..vs).map(|v| (v as f32 / vs as f32 * TAU).sin_cos()));
        for u in 0..us {
            let ring = shape(u as f32 / us as f32 * TAU);
            let round = self.round.iter().enumerate();
            self.points
                .extend(round.map(|(v, angle)| turn.apply(ring(v, *angle))));
        }
        // The ends need not meet with the same orientation, so no wrapping in u.
        let rings = self.points.chunks(vs);
        for (u, (ring, next)) in rings.clone().zip(rings.skip(1)).enumerate() {
            for (v, (here, beside)) in ring.iter().copied().zip(next).enumerate() {
                let (x, y, near) = see(here);
                let (column, row) = canvas.place(x, y);
                // Most points are behind others, and their light does not matter.
                if canvas.hides(column, row, near) {
                    continue;
                }
                let (pu, pv) = (u as f32 / us as f32, v as f32 / vs as f32);
                if skin.lattice && quick::part(pu * 34.0) > 0.45 && quick::part(pv * 12.0) > 0.3 {
                    continue;
                }
                let across = sub(*beside, here);
                let along = sub(ring[if v + 1 == vs { 0 } else { v + 1 }], here);
                let mut normal = normal(cross(across, along));
                // Seen from the back, the other side is what is lit.
                if dot(normal, [here[0], here[1], here[2] + EYE]) > 0.0 {
                    normal = normal.map(|part| -part);
                }
                let lit = dot(normal, LAMP).max(0.0);
                let light = 0.12 + 0.75 * lit + 0.5 * lit.powi(12) + (near - 1.0) * 0.4;
                canvas.set(column, row, near, light.max(0.1), (skin.hue)(pu, pv), 0);
            }
        }
    }
}

/// How many steps cover `length` units without holes. Limited, so that a very
/// large window does not get slow.
fn steps(canvas: &Canvas, length: f32) -> usize {
    let (most, fine) = match (canvas.is_fine(), canvas.sparse) {
        (true, false) => (70.0, 1.0),
        (true, true) => (45.0, 1.0),
        (false, _) => (45.0, 2.0),
    };
    ((canvas.unit().min(most) * fine * length * 1.25) as usize).max(8)
}

#[derive(Default)]
pub struct Donut(Surface);

impl Scene for Donut {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let sound = tick.sound;
        let tube = 0.27 + 0.07 * sound.bass + 0.04 * sound.beat;
        let spin = tick.turn(0.9);
        let turn = Turn::new(tick.turn(0.7) + 0.9, tick.turn(0.43));
        let counts = (steps(canvas, 5.6), steps(canvas, 2.6));
        let skin = Skin {
            hue: |u, v| u + v * 0.5,
            lattice: false,
        };
        let waves: Vec<f32> = (0..counts.1)
            .map(|v| v as f32 / counts.1 as f32 * TAU)
            .map(|v| 0.16 * (0.5 + 0.5 * (v * 6.0 + spin).cos()))
            .collect();
        let waves = &waves;
        self.0.draw(canvas, counts, turn, &skin, |u| {
            // The spectrum stands on the skin and runs around the ring.
            let (note, (su, cu)) = (sound.around(u / TAU), u.sin_cos());
            move |v, (sv, cv)| {
                let radius = tube + note * waves[v];
                let ring = 0.58 + radius * cv;
                [ring * cu, radius * sv, ring * su]
            }
        });
    }
}

#[derive(Default)]
pub struct Knot(Surface);

impl Scene for Knot {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        // How often each goes around the ring and through its hole.
        const KNOTS: [(f32, f32); 5] = [(2.0, 3.0), (3.0, 4.0), (2.0, 5.0), (3.0, 5.0), (5.0, 2.0)];
        const STAY: f64 = 12.0;
        // In the last quarter of its time, each knot bends into the next one.
        let index = tick.turn_of(KNOTS.len(), STAY);
        let (this, next) = (KNOTS[index], KNOTS[(index + 1) % KNOTS.len()]);
        let part = ((tick.time / STAY).fract() as f32 * 4.0 - 3.0).max(0.0);
        let part = part * part * (3.0 - 2.0 * part);
        let most = this.0.max(this.1).max(next.0.max(next.1));
        let sound = tick.sound;
        let curve = |(p, q): (f32, f32), t: f32| {
            let ring = 0.55 + 0.25 * (q * t).cos();
            [
                ring * (p * t).cos(),
                ring * (p * t).sin(),
                0.3 * (q * t).sin(),
            ]
        };
        let centre = |t: f32| -> V3 {
            let here = curve(this, t);
            if part == 0.0 {
                return here;
            }
            let there = curve(next, t);
            std::array::from_fn(|i| here[i] + (there[i] - here[i]) * part)
        };
        let turn = Turn::new(tick.turn(0.5), tick.turn(0.8));
        let counts = (steps(canvas, 4.2 * most), steps(canvas, 1.0));
        let skin = Skin {
            hue: |u, _| u * 3.0,
            lattice: false,
        };
        self.0.draw(canvas, counts, turn, &skin, |u| {
            let (before, here, after) = (centre(u - 0.02), centre(u), centre(u + 0.02));
            let forward = normal(sub(after, before));
            let sum = [
                before[0] + after[0],
                before[1] + after[1],
                before[2] + after[2],
            ];
            let side = normal(cross(forward, sum));
            let up = cross(side, forward);
            let radius =
                0.075 + 0.03 * sound.bass + 0.02 * sound.beat + 0.075 * sound.around(u / TAU * 2.0);
            move |_, (sin, cos)| {
                std::array::from_fn(|i| here[i] + radius * (cos * side[i] + sin * up[i]))
            }
        });
    }
}

#[derive(Default)]
pub struct Klein(Surface);

impl Scene for Klein {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let sound = tick.sound;
        let turn = Turn::new(0.35 * tick.turn(0.5).sin(), tick.turn(0.8));
        let counts = (steps(canvas, 5.0), steps(canvas, 3.2));
        let skin = Skin {
            hue: |u, v| u * 2.0 + v,
            lattice: true,
        };
        let size = 0.42 + 0.03 * sound.bass + 0.05 * sound.beat;
        self.0.draw(canvas, counts, turn, &skin, |u| {
            // The usual formula for the bottle; half a turn of u closes it.
            let u = u / 2.0;
            let (su, cu) = u.sin_cos();
            let swell = 1.0 + 0.5 * sound.around(u / PI);
            let (c2, c4) = (cu * cu, cu.powi(4));
            let c6 = c4 * c2;
            move |_, (sv, cv)| {
                let (sv, cv) = (sv * swell, cv * swell);
                let x = -2.0 / 15.0
                    * cu
                    * (3.0 * cv - 30.0 * su + 90.0 * c4 * su - 60.0 * c6 * su + 5.0 * cu * cv * su);
                let y = -1.0 / 15.0
                    * su
                    * (3.0 * cv - 3.0 * c2 * cv - 48.0 * c4 * cv + 48.0 * c6 * cv - 60.0 * su
                        + 5.0 * cu * cv * su
                        - 5.0 * c2 * cu * cv * su
                        - 80.0 * c4 * cu * cv * su
                        + 80.0 * c6 * cu * cv * su);
                let z = 2.0 / 15.0 * (3.0 + 5.0 * cu * su) * sv;
                [x * size, (2.0 - y) * size, z * size]
            }
        });
    }
}
