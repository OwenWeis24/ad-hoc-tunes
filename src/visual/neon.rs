//! Light on fine dots, with a glow around it, as characters of a terminal.

use super::palette::ink_on_light;

pub type Rgb = (u8, u8, u8);
/// Red, green and blue. 1.0 is as bright as a colour gets.
pub type Light = [f32; 3];

/// One character of the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub symbol: char,
    pub ink: Rgb,
    /// The colour behind the character. `None` leaves what is there.
    pub paper: Option<Rgb>,
}

/// What the characters are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Ascii,
    /// Braille characters, which have eight dots each.
    Dots,
    /// Half blocks, two to a character.
    Blocks,
}

impl Style {
    /// Dots of a character, across and down.
    pub fn dots(self) -> (usize, usize) {
        match self {
            Self::Ascii => (1, 1),
            Self::Dots => (2, 4),
            Self::Blocks => (1, 2),
        }
    }
}

/// What is behind the light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// Painted black everywhere.
    Black,
    /// The terminal's own. Its colour, if that is known, shines through dim light.
    /// The glow is mixed with it and painted only if asked for.
    Dark {
        color: Option<Rgb>,
        glows: bool,
    },
    Light,
}

/// What is known about the terminal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Terminal {
    pub light: bool,
    /// Its background, if it tells and can show it exactly.
    pub color: Option<Rgb>,
}

impl Terminal {
    /// Its own background, with or without a glow painted over it.
    pub fn backdrop(self, glows: bool) -> Backdrop {
        match self {
            Self { light: true, .. } => Backdrop::Light,
            Self { color, .. } => Backdrop::Dark {
                color,
                // Beside an unknown colour, every painted one would be a blob.
                glows: glows && color.is_some(),
            },
        }
    }
}

/// Colours are rounded to this many levels, so that a terminal only has to redraw
/// what really looks different.
const LEVELS: f32 = 24.0;
/// The same for few colours, which is much less to send.
const FEW_LEVELS: f32 = 8.0;
const RAMP: &[u8] = b" .,:;=+*#%@";
/// What is left of an old light below this is nothing. It could not be seen, and
/// numbers that get smaller for ever are slow to calculate with.
const GONE: f32 = 0.002;

/// A picture made of light, which fades slowly if one wants trails.
pub struct Film {
    style: Style,
    /// Whether to use few colours only.
    pub few: bool,
    /// In characters.
    size: (usize, usize),
    light: Vec<Light>,
    /// Light per character, blurred.
    glow: Vec<Light>,
    /// Room for blurring.
    old: Vec<Light>,
    sums: Vec<Light>,
    cells: Vec<Glyph>,
}

impl Film {
    pub fn new() -> Self {
        Self {
            style: Style::Ascii,
            few: false,
            size: (0, 0),
            light: Vec::new(),
            glow: Vec::new(),
            old: Vec::new(),
            sums: Vec::new(),
            cells: Vec::new(),
        }
    }

    /// Prepares the next picture. `stay` is how much of the last one is left.
    pub fn start(&mut self, style: Style, width: usize, height: usize, stay: f32) {
        if self.size != (width, height) || self.style != style {
            (self.size, self.style) = ((width, height), style);
            let (across, down) = style.dots();
            self.light = vec![[0.0; 3]; width * across * height * down];
        } else if stay <= 0.0 {
            self.light.fill([0.0; 3]);
        } else {
            for light in self.light.iter_mut().flatten() {
                let left = *light * stay;
                *light = if left < GONE { 0.0 } else { left };
            }
        }
    }

    /// Row after row.
    pub fn light(&self) -> &[Light] {
        &self.light
    }

    /// Row after row.
    pub fn light_mut(&mut self) -> &mut [Light] {
        &mut self.light
    }

    /// The characters, row after row, and how many a row has.
    pub fn picture(&self) -> (&[Glyph], usize) {
        (&self.cells, self.size.0)
    }

    /// Turns light into characters. `strength` is that of the glow.
    pub fn write(&mut self, strength: f32, backdrop: Backdrop) {
        // Light around things cannot be seen on something bright.
        let (black, glows) = match backdrop {
            Backdrop::Black => (true, true),
            Backdrop::Dark { glows, .. } => (false, glows),
            Backdrop::Light => (false, false),
        };
        let strength = if glows { strength } else { 0.0 };
        self.blur(strength);
        let (across, down) = self.style.dots();
        let (width, height) = self.size;
        let levels = &Levels::new(if self.few { FEW_LEVELS } else { LEVELS });
        let paint = |light: Light| {
            let color = rgb(light, 1.0, levels);
            match backdrop {
                Backdrop::Black => color,
                Backdrop::Light => ink_on_light(color),
                Backdrop::Dark {
                    color: Some(under), ..
                } => over(under, color),
                // Dim light would look black on anything that is not.
                Backdrop::Dark { .. } => {
                    let dim = brightest(light);
                    rgb(
                        light.map(|part| part * (0.45 / dim.max(0.01)).max(1.0)),
                        1.0,
                        levels,
                    )
                }
            }
        };
        let light = &self.light;
        let at = |column: usize, row: usize| light[row * width * across + column];
        let places = (0..height).flat_map(|row| (0..width).map(move |column| (column, row)));
        let cells = places.zip(&self.glow).map(|((column, row), glow)| {
            let halo = glow.map(|part| part * strength * 0.55);
            // Where nothing glows, the terminal has nothing to do.
            let glow = rgb(halo, 0.62, levels);
            let paper = match backdrop {
                Backdrop::Black => Some(glow),
                Backdrop::Dark {
                    color: Some(under), ..
                } if glow != (0, 0, 0) => Some(over(under, glow)),
                _ => None,
            };
            let mut cell = Glyph {
                symbol: ' ',
                ink: (0, 0, 0),
                paper,
            };
            match (across, down) {
                (2, 4) => {
                    let mut bits = 0;
                    let mut sum = [0.0; 3];
                    let mut lit = 0.0;
                    for (dx, dy, bit) in BRAILLE {
                        let dot = at(column * 2 + dx, row * 4 + dy);
                        if brightest(dot) > 0.17 {
                            bits |= bit;
                            lit += 1.0;
                            for (sum, part) in sum.iter_mut().zip(dot) {
                                *sum += part;
                            }
                        }
                    }
                    if bits != 0 {
                        cell.symbol = char::from_u32(0x2800 + bits).unwrap_or('.');
                        cell.ink = paint(sum.map(|part| part / lit * 1.25));
                    }
                }
                (1, 2) => {
                    let mix = |dot: Light| {
                        let mut dot = dot;
                        for (part, halo) in dot.iter_mut().zip(halo) {
                            // Elsewhere the glow is behind the blocks already.
                            *part = part.max(if black { halo * 0.6 } else { 0.0 });
                        }
                        dot
                    };
                    let (upper, lower) = (mix(at(column, row * 2)), mix(at(column, row * 2 + 1)));
                    let lit = |dot| brightest(dot) > if black { 0.03 } else { 0.13 };
                    // Half a character stays free if only the other one shines.
                    (cell.symbol, cell.ink) = match (lit(upper), lit(lower)) {
                        (true, both) => {
                            if both {
                                cell.paper = Some(paint(lower));
                            }
                            ('▀', paint(upper))
                        }
                        (false, true) => ('▄', paint(lower)),
                        (false, false) => (' ', cell.ink),
                    };
                }
                _ => {
                    let dot = at(column, row);
                    let last = RAMP.len() - 1;
                    let step = (brightest(dot).min(1.0) * last as f32).round() as usize;
                    cell.symbol = RAMP[step.min(last)].into();
                    // The character says how dark it is; the colour can stay clear.
                    let clear = 0.55 + 0.45 * brightest(dot).min(1.0);
                    let scale = clear / brightest(dot).max(0.01);
                    cell.ink = paint(dot.map(|part| part * scale));
                }
            }
            cell
        });
        self.cells.clear();
        self.cells.extend(cells);
    }

    /// Spreads the light of every character over its neighbours.
    fn blur(&mut self, strength: f32) {
        let (width, height) = self.size;
        let (across, down) = self.style.dots();
        self.glow.clear();
        self.glow.resize(width * height, [0.0; 3]);
        if strength <= 0.0 || width * height == 0 {
            return;
        }
        let share = 1.0 / (across * down) as f32;
        for (row, lights) in self.light.chunks(width * across).enumerate() {
            let glow = &mut self.glow[row / down * width..][..width];
            for (glow, lights) in glow.iter_mut().zip(lights.chunks(across)) {
                for light in lights {
                    for (glow, light) in glow.iter_mut().zip(light) {
                        *glow += light * share;
                    }
                }
            }
        }
        // Two rounds of a plain mean look much like a soft lamp. Characters are
        // twice as high as wide, so it reaches twice as many columns.
        for _ in 0..2 {
            self.old.clone_from(&self.glow);
            for (row, old) in self.glow.chunks_mut(width).zip(self.old.chunks(width)) {
                smooth(row, old, 1, 3, &mut self.sums);
            }
            self.old.clone_from(&self.glow);
            smooth(&mut self.glow, &self.old, width, 1, &mut self.sums);
        }
    }
}

/// Column, row and number of the dots of a Braille character.
const BRAILLE: [(usize, usize, u32); 8] = [
    (0, 0, 0x01),
    (0, 1, 0x02),
    (0, 2, 0x04),
    (1, 0, 0x08),
    (1, 1, 0x10),
    (1, 2, 0x20),
    (0, 3, 0x40),
    (1, 3, 0x80),
];

pub fn brightest(light: Light) -> f32 {
    light[0].max(light[1]).max(light[2])
}

/// Light in front of a dark colour. It is never darker than that.
fn over(under: Rgb, light: Rgb) -> Rgb {
    let mix = |under: u8, light: u8| {
        let (under, light) = (u16::from(under), u16::from(light));
        (under + (255 - under) * light / 255) as u8
    };
    (
        mix(under.0, light.0),
        mix(under.1, light.1),
        mix(under.2, light.2),
    )
}

/// The numbers of a colour, rounded to a few levels.
struct Levels {
    most: f32,
    bytes: [u8; LEVELS as usize + 1],
}

impl Levels {
    /// At most `LEVELS`.
    fn new(most: f32) -> Self {
        let byte = |n: usize| (n as f32 / most * 255.0) as u8;
        Self {
            most,
            bytes: std::array::from_fn(byte),
        }
    }
}

/// Light that is stronger than a colour can be turns towards white.
fn rgb(light: Light, most: f32, levels: &Levels) -> Rgb {
    let over = (brightest(light) - 1.0).max(0.0) * 0.35;
    let [r, g, b] = light.map(|part| {
        let part = (part + over).clamp(0.0, 1.0).min(most);
        levels.bytes[((part * levels.most + 0.5) as usize).min(levels.bytes.len() - 1)]
    });
    (r, g, b)
}

/// The mean of each line and `reach` lines on either side. A line is `width`
/// values that lie side by side. `sums` is only room to work in.
fn smooth(new: &mut [Light], old: &[Light], width: usize, reach: usize, sums: &mut Vec<Light>) {
    let line = |n: usize| old.get(n * width..(n + 1) * width);
    let add = |sums: &mut [Light], line: &[Light], sign: f32| {
        for (sum, light) in sums.iter_mut().flatten().zip(line.iter().flatten()) {
            *sum += light * sign;
        }
    };
    sums.clear();
    sums.resize(width, [0.0; 3]);
    for line in (0..reach).filter_map(line) {
        add(sums, line, 1.0);
    }
    let count = (2 * reach + 1) as f32;
    for (n, new) in new.chunks_mut(width).enumerate() {
        if let Some(next) = line(n + reach) {
            add(sums, next, 1.0);
        }
        if let Some(gone) = n.checked_sub(reach + 1).and_then(line) {
            add(sums, gone, -1.0);
        }
        for (new, sum) in new.iter_mut().flatten().zip(sums.iter().flatten()) {
            // Rounding must not leave less than nothing.
            *new = sum.max(0.0) / count;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNDER: Rgb = (40, 42, 54);

    /// A bright line, a dim one, and nothing around them.
    fn film(style: Style, backdrop: Backdrop) -> Film {
        let mut film = Film::new();
        film.start(style, 40, 12, 0.0);
        let width = 40 * style.dots().0;
        for (n, light) in film.light_mut().iter_mut().enumerate() {
            match n % width {
                10 => *light = [1.0, 0.2, 0.8],
                30 => *light = [0.2, 0.05, 0.15],
                _ => {}
            }
        }
        film.write(1.5, backdrop);
        film
    }

    #[test]
    fn nothing_is_darker_than_the_background_of_the_terminal() {
        let is_dark = |(r, g, b): Rgb| r < UNDER.0 || g < UNDER.1 || b < UNDER.2;
        for style in [Style::Ascii, Style::Dots, Style::Blocks] {
            let terminal = Terminal {
                light: false,
                color: Some(UNDER),
            };
            for glows in [true, false] {
                let film = film(style, terminal.backdrop(glows));
                let cells = film.picture().0;
                assert!(cells.iter().any(|cell| cell.symbol != ' '));
                // Two halves of a block that are both lit are the picture itself.
                let painted = |cell: &Glyph| cell.paper.is_some() && cell.symbol != '▀';
                assert_eq!(cells.iter().any(painted), glows, "{style:?}");
                for cell in cells {
                    assert!(
                        cell.symbol == ' ' || !is_dark(cell.ink),
                        "{style:?} {cell:?}"
                    );
                    assert!(!cell.paper.is_some_and(is_dark), "{style:?} {cell:?}");
                }
            }
        }
    }

    #[test]
    fn nothing_is_painted_beside_an_unknown_or_a_light_background() {
        for light in [true, false] {
            for style in [Style::Ascii, Style::Dots, Style::Blocks] {
                let film = film(style, Terminal { light, color: None }.backdrop(true));
                // Two halves of a block that are both lit are the picture itself.
                let painted = |cell: &&Glyph| cell.paper.is_some() && cell.symbol != '▀';
                assert_eq!(film.picture().0.iter().filter(painted).count(), 0);
            }
        }
    }
}
