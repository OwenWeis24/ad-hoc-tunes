//! Shapes in four dimensions. They turn in planes that our space does not have
//! and are then projected twice: from 4D to 3D, and from there to the screen.

use std::f32::consts::{FRAC_1_SQRT_2, TAU};

use super::shapes::{Turn, see};
use super::{Canvas, Scene, Tick};

type V4 = [f32; 4];

/// Turns in the plane of two axes.
fn turn(point: &mut V4, a: usize, b: usize, (sin, cos): (f32, f32)) {
    (point[a], point[b]) = (
        point[a] * cos - point[b] * sin,
        point[a] * sin + point[b] * cos,
    );
}

/// A regular solid, as corners at distance 1 and the edges between them.
pub struct Polytope {
    corners: Vec<V4>,
    edges: Vec<(usize, usize)>,
    /// Few edges are drawn as strokes, many as light.
    strokes: bool,
}

impl Polytope {
    pub fn tesseract() -> Self {
        let corners = (0..16)
            .map(|n| std::array::from_fn(|axis| if n >> axis & 1 == 0 { -0.5 } else { 0.5 }))
            .collect();
        Self::new(corners, true)
    }

    pub fn cell_24() -> Self {
        let mut corners = Vec::new();
        for a in 0..4 {
            for b in a + 1..4 {
                for signs in 0..4 {
                    let mut corner = [0.0; 4];
                    corner[a] = if signs & 1 == 0 {
                        FRAC_1_SQRT_2
                    } else {
                        -FRAC_1_SQRT_2
                    };
                    corner[b] = if signs & 2 == 0 {
                        FRAC_1_SQRT_2
                    } else {
                        -FRAC_1_SQRT_2
                    };
                    corners.push(corner);
                }
            }
        }
        Self::new(corners, true)
    }

    pub fn cell_600() -> Self {
        let golden = f32::midpoint(1.0, 5f32.sqrt());
        let mut corners = Self::tesseract().corners;
        for axis in 0..4 {
            for sign in [-1.0, 1.0] {
                let mut corner = [0.0; 4];
                corner[axis] = sign;
                corners.push(corner);
            }
        }
        // Every even order of these four values, with every choice of signs.
        let values = [golden / 2.0, 0.5, 0.5 / golden, 0.0];
        for order in 0..256usize {
            let order: [usize; 4] = std::array::from_fn(|i| order >> (2 * i) & 3);
            let swaps = (0..4)
                .flat_map(|a| (a + 1..4).map(move |b| (a, b)))
                .filter(|(a, b)| order[*a] > order[*b])
                .count();
            let all_different = (0..4).all(|value| order.contains(&value));
            if !all_different || swaps % 2 == 1 {
                continue;
            }
            for signs in 0..8 {
                corners.push(order.map(|value| {
                    let negative = value < 3 && signs >> value & 1 == 1;
                    if negative {
                        -values[value]
                    } else {
                        values[value]
                    }
                }));
            }
        }
        Self::new(corners, false)
    }

    /// In a regular solid the edges join the corners that are nearest.
    fn new(corners: Vec<V4>, strokes: bool) -> Self {
        let distance = |a: usize, b: usize| {
            (0..4)
                .map(|i| (corners[a][i] - corners[b][i]).powi(2))
                .sum::<f32>()
        };
        let pairs = || (0..corners.len()).flat_map(|a| (0..a).map(move |b| (a, b)));
        let shortest = pairs().map(|(a, b)| distance(a, b)).fold(9.0, f32::min);
        let edges = pairs()
            .filter(|(a, b)| distance(*a, *b) < shortest * 1.01)
            .collect();
        Self {
            corners,
            edges,
            strokes,
        }
    }
}

impl Scene for Polytope {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        let sound = tick.sound;
        let turns = [
            (0, 3, tick.turn(0.55)),
            (1, 2, tick.turn(0.31)),
            (1, 3, tick.turn(0.23)),
            (0, 2, tick.turn(0.37)),
        ]
        .map(|(a, b, angle)| (a, b, angle.sin_cos()));
        let size = 1.12 + 0.12 * sound.bass + 0.1 * sound.beat;
        let points: Vec<_> = self
            .corners
            .iter()
            .enumerate()
            .map(|(index, corner)| {
                let mut p = *corner;
                for (a, b, angle) in turns {
                    turn(&mut p, a, b, angle);
                }
                // Each corner jumps out with a note of its own.
                let out = 1.0 + 0.22 * sound.around(index as f32 / self.corners.len() as f32);
                let scale = size * out / (2.3 - p[3]);
                let (x, y, near) = see([p[0] * scale, p[1] * scale, p[2] * scale]);
                ((x * 1.35, y * 1.35, near), p[3])
            })
            .collect();
        for (a, b) in &self.edges {
            let ((from, w1), (to, w2)) = (points[*a], points[*b]);
            // What is nearer to us in the fourth dimension is brighter.
            let w = f32::midpoint(w1, w2);
            let light = if self.strokes {
                0.62 + 0.45 * w
            } else {
                0.42 + 0.55 * w
            };
            canvas.line(
                from,
                to,
                light + 0.2 * sound.beat,
                0.5 + 0.35 * w,
                self.strokes,
            );
        }
        if self.strokes {
            for ((x, y, near), w) in &points {
                let (column, row) = canvas.place(*x, *y);
                let ink = if *w > 0.2 {
                    b'@'
                } else if *w > -0.3 {
                    b'O'
                } else {
                    b'o'
                };
                canvas.set(column, row, near + 0.05, 0.8 + 0.4 * w, 0.5 + 0.35 * w, ink);
            }
        }
    }
}

/// Every point of an ordinary sphere stands for one circle on the 4D sphere,
/// and any two of these circles are linked. Rings of points become nested tori.
pub struct Hopf;

impl Scene for Hopf {
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>) {
        const RINGS: usize = 4;
        const CIRCLES: usize = 14;
        let sound = tick.sound;
        let steps = (canvas.unit().min(45.0) * 11.0) as usize + 8;
        let view = Turn::new(tick.turn(0.29) + 0.8, tick.turn(0.41));
        let (deep, slide) = (tick.turn(0.33).sin_cos(), tick.turn(0.5));
        for ring in 0..RINGS {
            let place = (ring as f32 + 0.5) / RINGS as f32;
            let strength = sound.at(place);
            let tilt = 0.35 + 0.85 * place + 0.12 * strength;
            let (outer, inner) = tilt.sin_cos();
            for circle in 0..CIRCLES {
                let base = circle as f32 / CIRCLES as f32;
                let angle = base * TAU + slide * if ring % 2 == 0 { 1.0 } else { -1.0 };
                for step in 0..steps {
                    let along = step as f32 / steps as f32 * TAU;
                    let ((s1, c1), (s2, c2)) = ((along + angle).sin_cos(), along.sin_cos());
                    let mut p = [inner * c1, inner * s1, outer * c2, outer * s2];
                    turn(&mut p, 0, 3, deep);
                    // Seen from the pole of the 4D sphere, circles stay circles.
                    let scale = (0.42 + 0.05 * sound.bass) / (1.0 - p[3]).max(0.02);
                    let point = [p[0] * scale, p[1] * scale, p[2] * scale];
                    if point.iter().any(|part| part.abs() > 2.5) {
                        continue;
                    }
                    let (x, y, near) = see(view.apply(point));
                    let (column, row) = canvas.place(x, y);
                    let light = 0.25 + (near - 0.8) * 1.1 + 0.55 * strength + 0.25 * sound.beat;
                    canvas.set(
                        column,
                        row,
                        near,
                        light.clamp(0.1, 1.0),
                        base + place * 0.3,
                        0,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_solids_have_the_known_numbers_of_corners_and_edges() {
        for (solid, corners, edges) in [
            (Polytope::tesseract(), 16, 32),
            (Polytope::cell_24(), 24, 96),
            (Polytope::cell_600(), 120, 720),
        ] {
            assert_eq!((solid.corners.len(), solid.edges.len()), (corners, edges));
            for corner in solid.corners {
                let length: f32 = corner.iter().map(|x| x * x).sum();
                assert!((length - 1.0).abs() < 1e-5);
            }
        }
    }
}
