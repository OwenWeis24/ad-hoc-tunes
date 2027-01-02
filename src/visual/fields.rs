//! Scenes that calculate the light of every cell on its own.

use std::f32::consts::{PI, TAU};

use super::shapes::{Turn, V3, dot, normal};
use super::{Canvas, Scene, Tick, quick};

/// Brightness that rises and falls evenly.
fn triangle(x: f32) -> f32 {
    1.0 - (quick::part(x) * 2.0 - 1.0).abs()
}

/// How many points are calculated side by side.
const FEW: usize = 4;
const MANY: usize = 8;

/// Makes a function that tells for `N` points how many steps they need to escape,
/// smoothed, or `None` for those that do not. It follows all of them until the
/// last one is done, without a choice in between that depends on a single one.
macro_rules! escape {
    ($name:ident, $number:ident) => {
        fn $name<const N: usize>(
            (mut x, mut y): ([$number; N], [$number; N]),
            (cx, cy): ([$number; N], [$number; N]),
            limit: u32,
        ) -> [Option<f32>; N] {
            /// Between two looks at whether all are done.
            const STEPS: u32 = 8;
            const FAR: $number = 64.0;
            let mut steps = [0.0; N];
            // Points that come back to where they were never escape.
            let (mut old_x, mut old_y, mut next_check) = (x, y, STEPS);
            let mut n = 0;
            while n < limit {
                for _ in 0..STEPS {
                    for i in 0..N {
                        let (x2, y2) = (x[i] * x[i], y[i] * y[i]);
                        let stays = x2 + y2 <= FAR;
                        let new_y = 2.0 * x[i] * y[i] + cy[i];
                        let new_x = x2 - y2 + cx[i];
                        x[i] = if stays { new_x } else { x[i] };
                        y[i] = if stays { new_y } else { y[i] };
                        steps[i] += if stays { 1.0 } else { 0.0 };
                    }
                }
                n += STEPS;
                let is_done = |i: usize| {
                    x[i] * x[i] + y[i] * y[i] > FAR || (x[i] == old_x[i] && y[i] == old_y[i])
                };
                if (0..N).all(is_done) {
                    break;
                }
                if n >= next_check {
                    (old_x, old_y, next_check) = (x, y, next_check * 2);
                }
            }
            std::array::from_fn(|i| {
                let size = x[i] * x[i] + y[i] * y[i];
                let excess = (size.ln() / FAR.ln()).log2();
                (size > FAR).then(|| (steps[i] - excess) as f32)
            })
        }
    };
}

escape!(escape, f32);
// Deep in the Mandelbrot set, places are closer together than an `f32` can tell.
escape!(escape_exactly, f64);

/// Whether a point is in one of the two largest parts of the Mandelbrot set. The
/// steps for those would never end.
fn is_inside((x, y): (f64, f64)) -> bool {
    let (y2, away) = (y * y, x - 0.25);
    let q = away * away + y2;
    q * (q + away) <= 0.25 * y2 || (x + 1.0) * (x + 1.0) + y2 <= 0.0625
}

pub struct Mandelbrot;

impl Scene for Mandelbrot {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        /// A spiral on the edge of the set that stays detailed at any depth.
        const TARGET: (f64, f64) = (-0.743_643_887_037_151, 0.131_825_904_205_33);
        /// As a power of e. Further down, a small copy of the whole set fills the
        /// view and would need many thousands of steps for every cell.
        const DEEPEST: f64 = 13.0;
        // Down and up again, slowing to a halt at both ends, so the loop has no seam.
        let depth = DEEPEST * (0.5 - 0.5 * f64::from(tick.turn(0.11)).cos());
        let size = 1.5 * (-depth).exp() * f64::from(1.0 - 0.1 * tick.sound.beat);
        let (sin, cos) = f64::from(tick.turn(0.11)).sin_cos();
        let limit = 90 + (depth * 60.0) as u32;
        let (shift, sound) = (tick.turn(0.25) / TAU, tick.sound);
        // The whole set is easier to recognise from further left.
        let (cx, cy) = (TARGET.0 + 0.1 * size, TARGET.1);
        canvas.shade_many(tick.stride, |xs: [f32; FEW], y| {
            let place = xs.map(|x| {
                let (x, y) = (f64::from(x) * size, f64::from(y) * size);
                (cx + x * cos - y * sin, cy + x * sin + y * cos)
            });
            let steps = if place.into_iter().all(is_inside) {
                [None; FEW]
            } else {
                let start = ([0.0; FEW], [0.0; FEW]);
                escape_exactly(start, (place.map(|c| c.0), place.map(|c| c.1)), limit)
            };
            std::array::from_fn(|i| match steps[i] {
                // Faint ripples, so that the inside is dark but never black.
                None => {
                    let middle = quick::length(xs[i], y);
                    (
                        0.1 + (0.12 + 0.35 * sound.bass) * triangle(middle * 1.6 - 2.0 * shift),
                        0.5 + shift,
                    )
                }
                Some(n) => {
                    let ring = n.max(0.0).sqrt() * 0.9;
                    let glow = sound.around(ring * 0.25);
                    (
                        0.12 + 0.6 * triangle(ring - shift) + 0.4 * glow,
                        ring * 0.2 + shift,
                    )
                }
            })
        });
    }
}

pub struct Julia;

impl Scene for Julia {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let sound = tick.sound;
        // Just outside the edge of the Mandelbrot set, where the shapes are richest.
        let angle = tick.turn(0.13);
        let out = 1.03 + 0.035 * sound.bass;
        let (r, a) = (0.5 * out, angle);
        let cx = r * a.cos() - r * r * (2.0 * a).cos();
        let cy = r * a.sin() - r * r * (2.0 * a).sin();
        let (sin, cos) = tick.turn(0.1).sin_cos();
        let size = 1.25 - 0.1 * sound.beat;
        let shift = tick.turn(0.4) / TAU;
        canvas.shade_many(tick.stride, |xs: [f32; MANY], y| {
            let start = (
                xs.map(|x| (x * cos - y * sin) * size),
                xs.map(|x| (x * sin + y * cos) * size),
            );
            escape(start, ([cx; MANY], [cy; MANY]), 160).map(|steps| match steps {
                None => (0.95, shift),
                Some(n) => {
                    let n = n.max(0.0);
                    let light = 1.0 - (-n * 0.045).exp();
                    let glow = sound.around(n * 0.03);
                    (
                        light * (0.55 + 0.45 * triangle(n * 0.11 - shift)) + 0.25 * glow * light,
                        n * 0.02 + shift,
                    )
                }
            })
        });
    }
}

pub struct Tunnel;

impl Scene for Tunnel {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let sound = tick.sound;
        let ahead = (tick.flow * 2.2).rem_euclid(1000.0) as f32;
        let (bend_x, bend_y) = (0.4 * tick.turn(0.45).sin(), 0.3 * tick.turn(0.31).cos());
        let roll = tick.turn(0.35);
        canvas.shade(tick.stride, |x, y| {
            let (x, y) = (x - bend_x, y - bend_y);
            let angle = y.atan2(x);
            // The walls come closer where the notes are.
            let wall = 1.0 - 0.2 * sound.bass
                + 0.55 * sound.around(angle / TAU + 0.25)
                + 0.1 * (angle * 3.0 + roll).sin();
            let radius = (x * x + y * y).sqrt() * wall;
            let depth = 0.55 / radius.max(0.02);
            let along = depth * 2.0 + ahead;
            // Twelve tiles make a full turn, so nothing jumps where an angle starts over.
            let twist = (angle + roll) / PI * 6.0 + depth * 0.8;
            let tile = quick::part((quick::floor(along) + quick::floor(twist)) / 2.0) * 1.1;
            let seam = if quick::part(along) < 0.13 { 0.35 } else { 0.0 };
            let fog = (radius * 1.5).min(1.0);
            // A pulse runs towards the viewer with every beat.
            let away = (radius - 1.6 * (1.0 - sound.beat)).powi(2) * 18.0;
            let ring = if away < 9.0 {
                (-away).exp() * sound.beat
            } else {
                0.0
            };
            (
                fog * (0.2 + tile + seam) + 0.6 * ring,
                along * 0.06 + twist / 12.0,
            )
        });
    }
}

pub struct Sponge;

/// `N` points: all x, all y and all z.
type Points<const N: usize> = [[f32; N]; 3];

/// The distances to a Menger sponge: a cube from which crosses are cut, again
/// and again in every smaller cube that is left.
fn sponge<const N: usize>(p: &Points<N>) -> [f32; N] {
    // Unlike those of the standard library, these do not care for numbers gone
    // wrong, which would cost time.
    let more = |a: f32, b: f32| if a > b { a } else { b };
    let less = |a: f32, b: f32| if a < b { a } else { b };
    let mut distance: [f32; N] = std::array::from_fn(|i| {
        let [x, y, z] = [p[0][i].abs(), p[1][i].abs(), p[2][i].abs()];
        more(more(x, y), z) - 1.0
    });
    let mut scale = 1.0;
    for _ in 0..3 {
        for i in 0..N {
            let cut = |part: f32| {
                let part = quick::part(part * scale / 2.0) * 2.0 - 1.0;
                (1.0 - 3.0 * part.abs()).abs()
            };
            let (x, y, z) = (cut(p[0][i]), cut(p[1][i]), cut(p[2][i]));
            let cross = less(less(more(x, y), more(y, z)), more(z, x));
            distance[i] = more(distance[i], (cross - 1.0) / (scale * 3.0));
        }
        scale *= 3.0;
    }
    distance
}

impl Scene for Sponge {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        const REACH: f32 = 1.75;
        let sound = tick.sound;
        let turn = Turn::new(tick.turn(0.37), tick.turn(0.53));
        // The rays are turned instead of the cube.
        let back = |v: V3| {
            let [x, y, z] =
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|a| turn.apply(a));
            [dot(v, x), dot(v, y), dot(v, z)]
        };
        let away = 3.6 + 0.7 * tick.turn(0.21).sin() - 0.35 * sound.beat - 0.3 * sound.bass;
        let eye = back([0.0, 0.0, -away]);
        let lamp = back(normal([-0.5, 0.8, -0.6]));
        let shift = tick.turn(0.3) / TAU;
        canvas.shade_many(tick.stride, |xs: [f32; MANY], y| {
            const HIT: f32 = 0.004;
            let mut rays = [[0.0; MANY]; 3];
            let (mut far, mut end) = ([0.0; MANY], [0.0; MANY]);
            for (i, x) in xs.into_iter().enumerate() {
                let ray = back(normal([x * 0.55, y * 0.55, 1.0]));
                for (all, part) in rays.iter_mut().zip(ray) {
                    all[i] = part;
                }
                let closest = -dot(eye, ray);
                let miss = away * away - closest * closest;
                // Rays that pass the ball around the cube need no work.
                if miss <= REACH * REACH {
                    far[i] = closest - (REACH * REACH - miss).sqrt();
                    end[i] = closest + REACH;
                }
            }
            let at = |far: &[f32; MANY]| -> Points<MANY> {
                std::array::from_fn(|axis| {
                    std::array::from_fn(|i| eye[axis] + rays[axis][i] * far[i])
                })
            };
            let mut distance = [1.0; MANY];
            let mut steps = [0.0f32; MANY];
            for _ in 0..48 {
                if (0..MANY).all(|i| far[i] >= end[i] || distance[i] < HIT) {
                    break;
                }
                let next = sponge(&at(&far));
                for i in 0..MANY {
                    let goes = far[i] < end[i] && distance[i] >= HIT;
                    distance[i] = if goes { next[i] } else { distance[i] };
                    let step = if goes && next[i] >= HIT { next[i] } else { 0.0 };
                    far[i] += step;
                    steps[i] += if step > 0.0 { 1.0 } else { 0.0 };
                }
            }
            let places = at(&far);
            std::array::from_fn(|i| {
                if distance[i] >= HIT {
                    return (0.0, 0.0);
                }
                let p: V3 = std::array::from_fn(|axis| places[axis][i]);
                // The face that was hit shows in which direction it lies.
                let beside: Points<FEW> = std::array::from_fn(|axis| {
                    std::array::from_fn(|n| p[axis] + if n == axis { HIT } else { 0.0 })
                });
                let around = sponge(&beside);
                let slope: V3 = std::array::from_fn(|axis| around[axis] - distance[i]);
                let lit = dot(normal(slope), lamp).max(0.0);
                let shadow = 1.0 - steps[i] / 60.0;
                let size = p.iter().fold(0.0f32, |most, part| most.max(part.abs()));
                let glow = sound.at(1.0 - size) * 0.45;
                ((0.16 + 0.75 * lit + glow) * shadow, size * 0.6 + shift)
            })
        });
    }
}

/// Minimal surfaces, which part space into two mazes that never meet: the gyroid,
/// Schwarz P and Schwarz D. A ball of each, one after another.
pub struct Gyroid;

/// How strongly each of the three surfaces is there.
type Blend = [f32; 3];

/// Zero on the surface, with another sign in each of the two mazes.
fn minimal<const N: usize>(p: &Points<N>, blend: Blend) -> [f32; N] {
    let [gyroid, primitive, diamond] = blend;
    std::array::from_fn(|i| {
        let [x, y, z] = [p[0][i], p[1][i], p[2][i]];
        let [sx, sy, sz] = [x, y, z].map(quick::wave);
        let [cx, cy, cz] = [x, y, z].map(|turn| quick::wave(turn + 0.25));
        gyroid * (sx * cy + sy * cz + sz * cx)
            + primitive * (cx + cy + cz)
            + diamond * 1.4 * (cx * cy * cz - sx * sy * sz)
    })
}

impl Scene for Gyroid {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        const BALL: f32 = 1.3;
        const HIT: f32 = 0.006;
        /// How many times a surface repeats per unit.
        const DENSE: f32 = 1.25;
        const STAY: f64 = 11.0;
        let sound = tick.sound;
        let turn = Turn::new(tick.turn(0.29), tick.turn(0.41));
        let back = |v: V3| {
            let [x, y, z] =
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|a| turn.apply(a));
            [dot(v, x), dot(v, y), dot(v, z)]
        };
        let away = 3.75 - 0.2 * sound.beat - 0.15 * sound.bass;
        let eye = back([0.0, 0.0, -away]);
        let lamp = back(normal([-0.5, 0.8, -0.7]));
        // The surface moves through the ball.
        let slide = tick.turn(0.5) / TAU;
        let index = tick.turn_of(3, STAY);
        let part = (((tick.time / STAY).fract() * 4.0 - 3.0).max(0.0)) as f32;
        let part = part * part * (3.0 - 2.0 * part);
        let mut blend = [0.0; 3];
        blend[index] = 1.0 - part;
        blend[(index + 1) % 3] = part;
        let thick = 0.22 + 0.16 * sound.bass + 0.1 * sound.beat;
        let shift = tick.turn(0.3) / TAU;
        let inside = |p: &Points<MANY>| -> Points<MANY> {
            std::array::from_fn(|axis| p[axis].map(|part| part * DENSE + slide))
        };
        canvas.shade_many(tick.stride, |xs: [f32; MANY], y| {
            let mut rays = [[0.0; MANY]; 3];
            let (mut far, mut end) = ([0.0; MANY], [0.0; MANY]);
            for (i, x) in xs.into_iter().enumerate() {
                let ray = back(normal([x * 0.45, y * 0.45, 1.0]));
                for (all, part) in rays.iter_mut().zip(ray) {
                    all[i] = part;
                }
                let closest = -dot(eye, ray);
                let miss = away * away - closest * closest;
                if miss < BALL * BALL {
                    let half = (BALL * BALL - miss).sqrt();
                    (far[i], end[i]) = (closest - half, closest + half);
                }
            }
            let start = far;
            let at = |far: &[f32; MANY]| -> Points<MANY> {
                std::array::from_fn(|axis| {
                    std::array::from_fn(|i| eye[axis] + rays[axis][i] * far[i])
                })
            };
            let mut gap = [1.0; MANY];
            let mut value = [0.0; MANY];
            for _ in 0..44 {
                if (0..MANY).all(|i| far[i] >= end[i] || gap[i] < HIT) {
                    break;
                }
                let next = minimal(&inside(&at(&far)), blend);
                for i in 0..MANY {
                    let goes = far[i] < end[i] && gap[i] >= HIT;
                    // No steeper than this anywhere, so no step is too long.
                    let free = (next[i].abs() - thick) / (TAU * DENSE * 1.55);
                    gap[i] = if goes { free } else { gap[i] };
                    value[i] = if goes { next[i] } else { value[i] };
                    far[i] += if goes && free >= HIT { free } else { 0.0 };
                }
            }
            let places = at(&far);
            std::array::from_fn(|i| {
                if gap[i] >= HIT || far[i] >= end[i] {
                    return (0.0, 0.0);
                }
                let p: V3 = std::array::from_fn(|axis| places[axis][i]);
                let middle = dot(p, p).sqrt() / BALL;
                let note = sound.at(1.0 - middle);
                // Cut open by the ball: the wall itself shines.
                if far[i] - start[i] < 2.0 * HIT {
                    return (0.72 + 0.3 * note, 0.12 + shift);
                }
                let beside: Points<FEW> = std::array::from_fn(|axis| {
                    std::array::from_fn(|n| {
                        (p[axis] + if n == axis { 0.01 } else { 0.0 }) * DENSE + slide
                    })
                });
                let around = minimal(&beside, blend);
                let side = value[i].signum();
                let slope: V3 = std::array::from_fn(|axis| (around[axis] - around[3]) * side);
                let lit = dot(normal(slope), lamp).max(0.0);
                let depth = 1.0 - 0.5 * ((far[i] - start[i]) / BALL).min(1.5);
                let light = (0.14 + 0.62 * lit + 0.4 * note + 0.3 * lit.powi(8)) * depth;
                // Each maze has its own colour.
                (light, 0.25 + 0.25 * side + 0.15 * middle + shift)
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_knows_what_is_in_the_set() {
        let ([x, y], zero) = (
            ([[0.0, -1.0, 0.25, -0.12], [0.0, 0.0, 0.0, 0.74]]),
            [0.0; 4],
        );
        assert_eq!(escape_exactly((zero, zero), (x, y), 500), [None; 4]);
        for (x, y) in x.into_iter().zip(y).take(3) {
            assert!(is_inside((x, y)), "{x} {y}");
        }
        for place in [(0.26, 0.0), (-0.75, 0.1), (-1.26, 0.0), (0.4, 0.4)] {
            assert!(!is_inside(place), "{place:?}");
        }
        // Points that need long do not change what is said of the others.
        let steps = |cx: f64, cy: f64| {
            let all = ([0.0, cx, 0.31, 2.0], [0.0, cy, 0.0, 0.0]);
            escape_exactly((zero, zero), all, 500)[1].unwrap()
        };
        assert!(steps(0.3, 0.0) > steps(1.0, 1.0));
        let alone = escape_exactly(([0.0], [0.0]), ([0.3], [0.0]), 500)[0].unwrap();
        assert!((steps(0.3, 0.0) - alone).abs() < 1e-6);
    }

    #[test]
    fn the_sponge_has_holes_through_its_middle() {
        let distance = |[x, y, z]: V3| sponge(&[[x], [y], [z]])[0];
        assert!(distance([0.0, 0.0, 0.0]) > 0.0);
        assert!(distance([0.0, 0.0, -0.9]) > 0.0);
        assert!(distance([0.95, 0.95, 0.95]) < 0.0);
        assert!(distance([3.0, 0.0, 0.0]) >= 2.0);
    }
}
