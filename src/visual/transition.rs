//! How the picture of one scene turns into that of the next.

use super::Dice;
use super::canvas::{Canvas, Cell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    /// One shape bends into the other.
    Morph,
    Dissolve,
    Melt,
    Iris,
    Wipe,
    Glitch,
    Cut,
    /// Another one each time.
    Surprise,
}

impl Transition {
    pub const ALL: [Self; 8] = [
        Self::Morph,
        Self::Dissolve,
        Self::Melt,
        Self::Iris,
        Self::Wipe,
        Self::Glitch,
        Self::Cut,
        Self::Surprise,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Morph => "morph",
            Self::Dissolve => "dissolve",
            Self::Melt => "melt",
            Self::Iris => "iris",
            Self::Wipe => "wipe",
            Self::Glitch => "glitch",
            Self::Cut => "cut",
            Self::Surprise => "surprise",
        }
    }

    pub(super) fn settle(self, dice: &mut Dice) -> Self {
        match self {
            // The last two are no transitions of their own.
            Self::Surprise => Self::ALL[dice.below(Self::ALL.len() - 2)],
            other => other,
        }
    }
}

/// A character's place in both pictures.
struct Flight {
    from: (f32, f32),
    to: (f32, f32),
}

/// Where every place of a picture moves to in the other one. Both pictures go
/// on moving while they are bent into each other.
pub(super) struct Morph {
    there: Vec<(f32, f32)>,
    back: Vec<(f32, f32)>,
}

type Ink = (f32, f32);

impl Morph {
    pub fn new(old: &Canvas, new: &Canvas) -> Self {
        let (mut from, mut to) = (ink(old), ink(new));
        // An empty picture gathers in, or bursts from, the middle.
        let middle = (old.width() as f32 / 2.0, old.height() as f32 / 2.0);
        for side in [&mut from, &mut to] {
            if side.is_empty() {
                side.push(middle);
            }
        }
        let count = from.len().max(to.len());
        for side in [&mut from, &mut to] {
            // Spread evenly, so that no part of the smaller shape gets crowded.
            let few = std::mem::take(side);
            side.extend((0..count).map(|n| few[n * few.len() / count]));
        }
        let mut flights = Vec::with_capacity(count);
        pair(&mut from, &mut to, true, &mut flights);
        let ways = |turned: bool| {
            let ends = flights.iter().map(|flight| match turned {
                false => (flight.from, flight.to),
                true => (flight.to, flight.from),
            });
            field(old.width(), old.height(), ends)
        };
        Self {
            there: ways(false),
            back: ways(true),
        }
    }

    /// `part` goes from 0.0, which is exactly the old picture, to 1.0.
    pub fn draw(&self, out: &mut Canvas, part: f32, old: &Canvas, new: &Canvas) {
        let smooth = |x: f32| {
            let x = x.clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        let way = smooth(part);
        // The characters of one give way to those of the other on the road.
        let share = smooth((part - 0.15) / 0.7);
        let bow = (way * std::f32::consts::PI).sin() * 0.22;
        for (canvas, field, way, is_new) in [
            (old, &self.there, way, false),
            (new, &self.back, 1.0 - way, true),
        ] {
            let width = canvas.width().max(1);
            for (n, (cell, (dx, dy))) in canvas.cells().iter().zip(field).enumerate() {
                let (column, row) = (n % width, n / width);
                if cell.symbol() == ' ' || (noise(column, row) < share) != is_new {
                    continue;
                }
                // On a bow instead of a straight line. Rows are twice as high.
                let bow = if is_new { -bow } else { bow };
                out.set(
                    column as f32 + 0.5 + dx * way - dy * 2.0 * bow,
                    row as f32 + 0.5 + dy * way + dx / 2.0 * bow,
                    cell.light,
                    cell.light,
                    cell.hue,
                    cell.symbol() as u8,
                );
            }
        }
    }
}

/// The way from every cell, which is the mean of those that begin there. Cells
/// without one take that of a neighbour, for what moves there later.
fn field(
    width: usize,
    height: usize,
    ends: impl Iterator<Item = ((f32, f32), (f32, f32))>,
) -> Vec<(f32, f32)> {
    let mut sums = vec![(0.0, 0.0, 0.0f32); width * height];
    for (from, to) in ends {
        let (column, row) = (from.0 as usize, from.1 as usize);
        if let Some(sum) = sums.get_mut(row * width + column) {
            sum.0 += to.0 - from.0;
            sum.1 += to.1 - from.1;
            sum.2 += 1.0;
        }
    }
    let mut ways: Vec<Option<(f32, f32)>> = sums
        .iter()
        .map(|(x, y, count)| (*count > 0.0).then(|| (x / count, y / count)))
        .collect();
    for n in 0..ways.len() {
        let left = (n % width > 0).then(|| ways[n - 1]).flatten();
        let above = n.checked_sub(width).and_then(|n| ways[n]);
        ways[n] = ways[n].or(left).or(above);
    }
    for n in (0..ways.len()).rev() {
        let right = ((n + 1) % width > 0).then(|| ways.get(n + 1).copied().flatten());
        let below = ways.get(n + width).copied().flatten();
        ways[n] = ways[n].or(right.flatten()).or(below);
    }
    // Neighbours stay together, so that the shape bends and does not tear.
    let mut ways: Vec<(f32, f32)> = ways.into_iter().map(Option::unwrap_or_default).collect();
    for step in [1, width, 1, width] {
        let before = ways.clone();
        for (n, way) in ways.iter_mut().enumerate() {
            let near = |other: Option<usize>| {
                let other = other.filter(|other| step != 1 || other / width == n / width);
                other.and_then(|other| before.get(other)).copied()
            };
            let here = before[n];
            let a = near(n.checked_sub(step)).unwrap_or(here);
            let b = near(Some(n + step)).unwrap_or(here);
            *way = ((a.0 + b.0 + here.0) / 3.0, (a.1 + b.1 + here.1) / 3.0);
        }
    }
    ways
}

fn ink(canvas: &Canvas) -> Vec<Ink> {
    let width = canvas.width().max(1);
    canvas
        .cells()
        .iter()
        .enumerate()
        .filter(|(_, cell)| cell.symbol() != ' ')
        .map(|(n, _)| ((n % width) as f32 + 0.5, (n / width) as f32 + 0.5))
        .collect()
}

/// Halves both sets by their columns, then by their rows, and so on. What is
/// left over at the end lies in the same corner of both.
fn pair(from: &mut [Ink], to: &mut [Ink], by_column: bool, out: &mut Vec<Flight>) {
    if let ([a], [b]) = (&*from, &*to) {
        out.push(Flight { from: *a, to: *b });
        return;
    }
    let half = from.len() / 2;
    if half == 0 {
        return;
    }
    let order = |a: &Ink, b: &Ink| {
        if by_column {
            a.0.total_cmp(&b.0)
        } else {
            a.1.total_cmp(&b.1)
        }
    };
    from.select_nth_unstable_by(half, order);
    to.select_nth_unstable_by(half, order);
    let ((a, b), (c, d)) = (from.split_at_mut(half), to.split_at_mut(half));
    pair(a, c, !by_column, out);
    pair(b, d, !by_column, out);
}

/// The same random number for a cell in every picture.
pub(crate) fn noise(a: usize, b: usize) -> f32 {
    let mixed = (a as u32).wrapping_mul(374_761_393) ^ (b as u32).wrapping_mul(668_265_263);
    let mixed = (mixed ^ (mixed >> 13)).wrapping_mul(1_274_126_177);
    ((mixed ^ (mixed >> 16)) & 0xffff) as f32 / 65_536.0
}

/// Every style but `Morph`: takes each cell from one of the two pictures, which
/// both keep moving.
pub(super) fn blend(
    style: Transition,
    part: f32,
    old: &Canvas,
    new: &Canvas,
    out: &mut Canvas,
    dice: &mut Dice,
) {
    let (width, height) = (out.width(), out.height());
    // A bright seam runs between the pictures.
    let seam = |mut cell: Cell, distance: f32| {
        if distance.abs() < 0.03 {
            cell = Cell::spark(1.0 - distance.abs() * 12.0, cell.hue);
        }
        cell
    };
    for row in 0..height {
        let slip = if style == Transition::Glitch {
            let strength = (part * std::f32::consts::PI).sin();
            // Neighbouring rows slip together, like a tape that is damaged.
            let block = noise(row / 3, (part * 14.0) as usize);
            if block < strength * 0.7 {
                ((dice.roll() - 0.5) * strength * width as f32 * 0.35) as isize
            } else {
                0
            }
        } else {
            0
        };
        for column in 0..width {
            let (x, y) = (
                (column as f32 + 0.5) / width as f32,
                (row as f32 + 0.5) / height as f32,
            );
            let cell = match style {
                Transition::Dissolve => {
                    if noise(column, row) < part {
                        new.cell(column, row)
                    } else {
                        old.cell(column, row)
                    }
                }
                Transition::Wipe => {
                    let distance = (x + y) / 2.0 - (part * 1.1 - 0.05);
                    seam(
                        if distance < 0.0 {
                            new.cell(column, row)
                        } else {
                            old.cell(column, row)
                        },
                        distance,
                    )
                }
                Transition::Iris => {
                    let (px, py) = out.point(column, row);
                    let corner = out.point(0, 0);
                    let far = (px * px + py * py).sqrt() / (corner.0.hypot(corner.1)).max(0.01);
                    let distance = far - (part * 1.1 - 0.05);
                    seam(
                        if distance < 0.0 {
                            new.cell(column, row)
                        } else {
                            old.cell(column, row)
                        },
                        distance,
                    )
                }
                Transition::Melt => {
                    // Columns run down one after the other, faster and faster.
                    let wait = 0.35 * noise(column / 2, 7);
                    let fall = ((part - wait) / 0.65).clamp(0.0, 1.0);
                    let down = (fall * fall * height as f32 * 1.02) as usize;
                    match row.checked_sub(down) {
                        Some(from) => old.cell(column, from),
                        None => new.cell(column, row),
                    }
                }
                Transition::Glitch => {
                    let from = column.saturating_add_signed(slip).min(width - 1);
                    let source = if noise(row / 3, 91) < part { new } else { old };
                    let mut cell = source.cell(from, row);
                    if slip != 0 && dice.roll() < 0.06 {
                        cell = Cell::spark(dice.roll(), dice.roll());
                    }
                    cell
                }
                Transition::Morph | Transition::Cut | Transition::Surprise => new.cell(column, row),
            };
            out.put(column, row, cell);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(text: &str, width: usize) -> Canvas {
        let mut canvas = Canvas::new(width, text.len() / width);
        for (n, ink) in text.bytes().enumerate().filter(|(_, ink)| *ink != b' ') {
            canvas.set((n % width) as f32, (n / width) as f32, 0.0, 1.0, 0.0, ink);
        }
        canvas
    }

    fn text(canvas: &Canvas) -> String {
        canvas.cells().iter().map(Cell::symbol).collect()
    }

    #[test]
    fn every_style_begins_with_the_old_and_ends_with_the_new_picture() {
        let old = "a b c d e f g h    i j k l m n o";
        let new = "    XX      XX      XX      XX  ";
        let (a, b) = (picture(old, 8), picture(new, 8));
        for style in &Transition::ALL[..6] {
            let mut dice = Dice::new(3);
            let mut at = |part| {
                let mut out = Canvas::new(8, 4);
                if *style == Transition::Morph {
                    Morph::new(&a, &b).draw(&mut out, part, &a, &b);
                } else {
                    blend(*style, part, &a, &b, &mut out, &mut dice);
                }
                text(&out)
            };
            assert_eq!(at(0.0), old, "{style:?}");
            assert_eq!(at(1.0), new, "{style:?}");
        }
    }

    #[test]
    fn a_morph_copes_with_an_empty_picture() {
        let (empty, full) = (Canvas::new(5, 3), picture("x x x x x x x x", 5));
        for (a, b) in [(&empty, &full), (&full, &empty), (&empty, &empty)] {
            for part in [0.0, 0.5, 1.0] {
                Morph::new(a, b).draw(&mut Canvas::new(5, 3), part, a, b);
            }
        }
    }
}
