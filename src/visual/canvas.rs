/// From dark to bright.
const RAMP: &[u8] = b" .,:;=+*#%@";

/// One character of the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cell {
    /// Zero means: choose by brightness.
    ink: u8,
    /// 0.0 is dark and 1.0 bright.
    pub light: f32,
    /// A place on the palette, which repeats after 1.0.
    pub hue: f32,
}

impl Cell {
    /// A character chosen by brightness.
    pub fn spark(light: f32, hue: f32) -> Self {
        Self { ink: 0, light, hue }
    }

    /// Whether it is part of a line and not of a shaded area.
    pub fn is_line(&self) -> bool {
        self.ink != 0
    }

    pub fn symbol(&self) -> char {
        if self.ink != 0 {
            return self.ink.into();
        }
        let last = RAMP.len() - 1;
        RAMP[((self.light * last as f32).round() as usize).min(last)].into()
    }
}

/// A grid of characters. Shapes use coordinates in which the largest circle that
/// fits has radius 1, with the origin in the middle and y pointing up.
/// Characters are taken to be twice as high as wide. A finer grid can be used
/// instead, whose dots are square.
pub struct Canvas {
    /// How many times as high as wide a cell is.
    tall: f32,
    /// See `unit()`.
    unit: f32,
    /// Whether solid shapes may be made of fewer points.
    pub sparse: bool,
    width: usize,
    height: usize,
    cells: Vec<Cell>,
    /// How near the character in each cell is; larger is nearer.
    near: Vec<f32>,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        let mut canvas = Self {
            tall: 2.0,
            unit: 0.0,
            sparse: false,
            width,
            height,
            cells: vec![Cell::default(); width * height],
            near: vec![f32::MIN; width * height],
        };
        canvas.measure();
        canvas
    }

    pub fn clear(&mut self, width: usize, height: usize) {
        (self.width, self.height) = (width, height);
        self.cells.clear();
        self.cells.resize(width * height, Cell::default());
        self.near.clear();
        self.near.resize(width * height, f32::MIN);
        self.measure();
    }

    fn measure(&mut self) {
        self.unit = (self.width as f32 / self.tall).min(self.height as f32) / 2.0;
    }

    pub fn set_tall(&mut self, tall: f32) {
        self.tall = tall;
        self.measure();
    }

    pub fn tall(&self) -> f32 {
        self.tall
    }

    /// Whether its cells are dots, too small to be told apart.
    pub fn is_fine(&self) -> bool {
        self.tall < 2.0
    }

    /// How bright one of thousands of sparks should be. More of them share a
    /// character than a dot.
    pub fn dust(&self) -> f32 {
        if self.is_fine() { 1.0 } else { 0.4 }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// The cell at a place, or an empty one outside.
    pub fn cell(&self, column: usize, row: usize) -> Cell {
        let cell = self.cells.get(row * self.width + column);
        cell.filter(|_| column < self.width)
            .copied()
            .unwrap_or_default()
    }

    /// Replaces a cell, whatever is there.
    pub fn put(&mut self, column: usize, row: usize, cell: Cell) {
        if column < self.width
            && let Some(old) = self.cells.get_mut(row * self.width + column)
        {
            *old = cell;
        }
    }

    /// Rows per unit. A unit has as many columns or, with high cells, more.
    pub fn unit(&self) -> f32 {
        self.unit
    }

    /// Column and row of a point, which may be outside.
    pub fn place(&self, x: f32, y: f32) -> (f32, f32) {
        let unit = self.unit();
        (
            self.width as f32 / 2.0 + x * unit * self.tall,
            self.height as f32 / 2.0 - y * unit,
        )
    }

    /// The point in the middle of a cell.
    pub fn point(&self, column: usize, row: usize) -> (f32, f32) {
        let unit = self.unit().max(0.25);
        (
            (column as f32 + 0.5 - self.width as f32 / 2.0) / (unit * self.tall),
            (self.height as f32 / 2.0 - row as f32 - 0.5) / unit,
        )
    }

    fn index(&self, column: f32, row: f32) -> Option<usize> {
        // Also false if a calculation went wrong and gave no number.
        let inside =
            column >= 0.0 && row >= 0.0 && column < self.width as f32 && row < self.height as f32;
        inside.then(|| row as usize * self.width + column as usize)
    }

    /// Whether something at least as near is there already, or it is outside.
    pub fn hides(&self, column: f32, row: f32, near: f32) -> bool {
        self.index(column, row)
            .is_none_or(|index| near <= self.near[index])
    }

    /// Sets a cell by column and row, unless something nearer is there.
    pub fn set(&mut self, column: f32, row: f32, near: f32, light: f32, hue: f32, ink: u8) {
        if let Some(index) = self.index(column, row)
            && near > self.near[index]
        {
            self.near[index] = near;
            self.cells[index] = Cell {
                ink,
                light: light.clamp(0.0, 1.0),
                hue,
            };
        }
    }

    /// Adds light to whatever is there, like a spark on film.
    pub fn glow(&mut self, x: f32, y: f32, light: f32, hue: f32) {
        let (column, row) = self.place(x, y);
        if let Some(index) = self.index(column, row) {
            let cell = &mut self.cells[index];
            if light > cell.light {
                cell.hue = hue;
            }
            cell.light = (cell.light + light).min(1.0);
        }
    }

    /// A line between two points, each with its nearness. The characters follow
    /// its direction, or its brightness if `drawn` is false.
    pub fn line(&mut self, a: Point, b: Point, light: f32, hue: f32, drawn: bool) {
        let (from, to) = (self.place(a.0, a.1), self.place(b.0, b.1));
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let steps = dx.abs().max(dy.abs()).ceil();
        if !(0.0..2000.0).contains(&steps) {
            return;
        }
        let ink = if drawn { stroke(dx, dy) } else { 0 };
        for step in 0..=steps as usize {
            let part = step as f32 / steps.max(1.0);
            let near = a.2 + (b.2 - a.2) * part;
            self.set(
                from.0 + dx * part,
                from.1 + dy * part,
                near,
                light,
                hue,
                ink,
            );
        }
    }

    /// Calculates light and hue for every cell, or for every nth one, which its
    /// neighbours then share.
    pub fn shade(&mut self, stride: usize, mut f: impl FnMut(f32, f32) -> (f32, f32)) {
        self.shade_many(stride, |[x], y| [f(x, y)]);
    }

    /// The same for `N` places of a row at a time, which processors can do in
    /// hardly more time than one.
    pub fn shade_many<const N: usize>(
        &mut self,
        stride: usize,
        mut f: impl FnMut([f32; N], f32) -> [(f32, f32); N],
    ) {
        let stride = stride.max(1);
        // Characters are high, so columns are left out before rows are.
        let rows = if self.is_fine() {
            stride
        } else {
            stride.div_ceil(2)
        };
        for top in (0..self.height).step_by(rows) {
            for first in (0..self.width).step_by(stride * N) {
                let y = self.point(0, top).1;
                let xs = std::array::from_fn(|n| self.point(first + n * stride, top).0);
                for (n, (light, hue)) in f(xs, y).into_iter().enumerate() {
                    let light = if light.is_finite() {
                        light.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let cell = Cell { ink: 0, light, hue };
                    let left = (first + n * stride).min(self.width);
                    let end = (left + stride).min(self.width);
                    for row in top..(top + rows).min(self.height) {
                        self.cells[row * self.width + left..row * self.width + end].fill(cell);
                    }
                }
            }
        }
    }
}

/// x, y and nearness.
pub type Point = (f32, f32, f32);

/// The character for a line that goes this many columns and rows.
pub fn stroke(columns: f32, rows: f32) -> u8 {
    let rows = rows * 2.0;
    if rows.abs() < 0.45 * columns.abs() {
        b'-'
    } else if columns.abs() < 0.45 * rows.abs() {
        b'|'
    } else if (columns > 0.0) == (rows > 0.0) {
        b'\\'
    } else {
        b'/'
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearer_things_hide_others_and_outside_is_ignored() {
        let mut canvas = Canvas::new(4, 2);
        canvas.set(1.0, 1.0, 5.0, 1.0, 0.0, b'A');
        canvas.set(1.0, 1.0, 4.0, 1.0, 0.0, b'B');
        canvas.set(-0.1, 0.0, 9.0, 1.0, 0.0, b'C');
        canvas.set(f32::NAN, 0.0, 9.0, 1.0, 0.0, b'D');
        canvas.set(4.0, 0.0, 9.0, 1.0, 0.0, b'E');
        let text: String = canvas.cells().iter().map(Cell::symbol).collect();
        assert_eq!(text, "     A  ");
    }

    #[test]
    fn strokes_follow_the_line_as_seen() {
        let strokes = [(9.0, 0.0), (0.0, 5.0), (4.0, 2.0), (4.0, -2.0)];
        assert_eq!(strokes.map(|(x, y)| stroke(x, y)), *b"-|\\/");
    }
}
