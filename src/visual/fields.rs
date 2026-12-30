//! Scenes that calculate the light of every cell on its own.

use std::f32::consts::{PI, TAU};

use super::shapes::{Turn, V3, dot, normal};
use super::{Canvas, Scene, Tick};

/// Brightness that rises and falls evenly.
fn triangle(x: f32) -> f32 {
    1.0 - (x.rem_euclid(1.0) * 2.0 - 1.0).abs()
}

/// How many steps until the point escapes, smoothed, or `None` if it does not.
fn escape(mut x: f64, mut y: f64, cx: f64, cy: f64, limit: u32) -> Option<f32> {
    // Points that come back to where they were never escape.
    let (mut old_x, mut old_y, mut next_check) = (x, y, 8);
    for n in 0..limit {
        let (x2, y2) = (x * x, y * y);
        if x2 + y2 > 64.0 {
            let excess = ((x2 + y2).ln() / 64f64.ln()).log2();
            return Some((f64::from(n) - excess) as f32);
        }
        y = 2.0 * x * y + cy;
        x = x2 - y2 + cx;
        if x == old_x && y == old_y {
            return None;
        }
        if n == next_check {
            (old_x, old_y, next_check) = (x, y, next_check * 2);
        }
    }
    None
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
        canvas.shade(tick.stride, |x, y| {
            let middle = (x * x + y * y).sqrt();
            let (x, y) = (f64::from(x) * size, f64::from(y) * size);
            match escape(
                0.0,
                0.0,
                cx + x * cos - y * sin,
                cy + x * sin + y * cos,
                limit,
            ) {
                // Faint ripples, so that the inside is dark but never black.
                None => (
                    0.1 + (0.12 + 0.35 * sound.bass) * triangle(middle * 1.6 - 2.0 * shift),
                    0.5 + shift,
                ),
                Some(n) => {
                    let ring = n.max(0.0).sqrt() * 0.9;
                    let glow = sound.around(ring * 0.25);
                    (
                        0.12 + 0.6 * triangle(ring - shift) + 0.4 * glow,
                        ring * 0.2 + shift,
                    )
                }
            }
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
        let cx = f64::from(r * a.cos() - r * r * (2.0 * a).cos());
        let cy = f64::from(r * a.sin() - r * r * (2.0 * a).sin());
        let (sin, cos) = tick.turn(0.1).sin_cos();
        let size = 1.25 - 0.1 * sound.beat;
        let shift = tick.turn(0.4) / TAU;
        canvas.shade(tick.stride, |x, y| {
            let (x, y) = (x * size, y * size);
            let (x, y) = (f64::from(x * cos - y * sin), f64::from(x * sin + y * cos));
            match escape(x, y, cx, cy, 160) {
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
            }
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
            let tile = ((along.floor() + twist.floor()).rem_euclid(2.0)) * 0.55;
            let seam = if along.fract() < 0.13 { 0.35 } else { 0.0 };
            let fog = (radius * 1.5).min(1.0);
            // A pulse runs towards the viewer with every beat.
            let ring = (-(radius - 1.6 * (1.0 - sound.beat)).powi(2) * 18.0).exp() * sound.beat;
            (
                fog * (0.2 + tile + seam) + 0.6 * ring,
                along * 0.06 + twist / 12.0,
            )
        });
    }
}

pub struct Sponge;

/// The distance to a Menger sponge: a cube from which crosses are cut, again
/// and again in every smaller cube that is left.
fn sponge(p: V3) -> f32 {
    let q = p.map(|part| part.abs() - 1.0);
    let mut distance = q[0].max(q[1]).max(q[2]);
    let mut scale = 1.0;
    for _ in 0..3 {
        let a = p.map(|part| (part * scale).rem_euclid(2.0) - 1.0);
        scale *= 3.0;
        let [x, y, z] = a.map(|part| (1.0 - 3.0 * part.abs()).abs());
        let cross = x.max(y).min(y.max(z)).min(z.max(x));
        distance = distance.max((cross - 1.0) / scale);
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
        canvas.shade(tick.stride, |x, y| {
            let ray = back(normal([x * 0.55, y * 0.55, 1.0]));
            // Rays that pass the ball around the cube need no work.
            let closest = -dot(eye, ray);
            let miss = away * away - closest * closest;
            if miss > REACH * REACH {
                return (0.0, 0.0);
            }
            let mut far = closest - (REACH * REACH - miss).sqrt();
            for step in 0..48 {
                let p: V3 = std::array::from_fn(|i| eye[i] + ray[i] * far);
                let distance = sponge(p);
                if distance < 0.004 {
                    // The face that was hit shows in which direction it lies.
                    let e = 0.004;
                    let slope: V3 = std::array::from_fn(|i| {
                        let mut q = p;
                        q[i] += e;
                        sponge(q) - distance
                    });
                    let lit = dot(normal(slope), lamp).max(0.0);
                    let shadow = 1.0 - step as f32 / 60.0;
                    let size = p.iter().fold(0.0f32, |most, part| most.max(part.abs()));
                    let glow = sound.at(1.0 - size) * 0.45;
                    return ((0.16 + 0.75 * lit + glow) * shadow, size * 0.6 + shift);
                }
                far += distance;
                if far > closest + REACH {
                    break;
                }
            }
            (0.0, 0.0)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_knows_what_is_in_the_set() {
        for (x, y) in [(0.0, 0.0), (-1.0, 0.0), (0.25, 0.0), (-0.12, 0.74)] {
            assert_eq!(escape(0.0, 0.0, x, y, 500), None, "{x} {y}");
        }
        let near = escape(0.0, 0.0, 0.3, 0.0, 500).unwrap();
        let far = escape(0.0, 0.0, 1.0, 1.0, 500).unwrap();
        assert!(near > far);
    }

    #[test]
    fn the_sponge_has_holes_through_its_middle() {
        assert!(sponge([0.0, 0.0, 0.0]) > 0.0);
        assert!(sponge([0.0, 0.0, -0.9]) > 0.0);
        assert!(sponge([0.95, 0.95, 0.95]) < 0.0);
        assert!(sponge([3.0, 0.0, 0.0]) >= 2.0);
    }
}
