//! Writes pictures to the terminal with as few bytes as possible, and each one
//! at once.

use std::io::{self, Stdout, Write, stdout};

use ratatui::backend::{Backend, ClearType, WindowSize};
use ratatui::buffer::Cell;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::crossterm::{cursor, execute, queue, terminal};
use ratatui::layout::{Position, Size};
use ratatui::style::{Color, Modifier};

pub type Terminal = ratatui::Terminal<Screen<Stdout>>;

/// Takes over the terminal. `close` gives it back, also after a panic.
pub fn open() -> io::Result<Terminal> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        close();
        hook(info);
    }));
    enable_raw_mode()?;
    execute!(stdout(), EnterAlternateScreen)?;
    Terminal::new(Screen::new(stdout()))
}

pub fn close() {
    // Both are tried. If the terminal is gone, there is nobody to tell.
    let _ = disable_raw_mode();
    let _ = execute!(stdout(), LeaveAlternateScreen, cursor::Show);
}

/// Asks the terminal to show what comes between these only when it is complete.
/// One that does not know them ignores them.
const BEGIN: &[u8] = b"\x1b[?2026h";
const END: &[u8] = b"\x1b[?2026l";

/// Collects a whole picture before anything is written.
pub struct Screen<W> {
    out: W,
    bytes: Vec<u8>,
    colored: bool,
    hidden: bool,
}

impl<W: Write> Screen<W> {
    fn new(out: W) -> Self {
        Self {
            out,
            bytes: Vec::new(),
            // See no-color.org.
            colored: std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty()),
            hidden: false,
        }
    }
}

/// Appends the number of a colour, and what it is for: 38 for ink, 48 for paper.
fn color(bytes: &mut Vec<u8>, what: u8, color: Color) {
    let index = match color {
        Color::Reset => return number(bytes, b'[', what + 1),
        Color::Rgb(r, g, b) => {
            number(bytes, b'[', what);
            bytes.extend(b";2");
            for part in [r, g, b] {
                number(bytes, b';', part);
            }
            return;
        }
        Color::Indexed(index) => index,
        Color::Black => 0,
        Color::Red => 1,
        Color::Green => 2,
        Color::Yellow => 3,
        Color::Blue => 4,
        Color::Magenta => 5,
        Color::Cyan => 6,
        Color::Gray => 7,
        Color::DarkGray => 8,
        Color::LightRed => 9,
        Color::LightGreen => 10,
        Color::LightYellow => 11,
        Color::LightBlue => 12,
        Color::LightMagenta => 13,
        Color::LightCyan => 14,
        Color::White => 15,
    };
    number(bytes, b'[', what);
    bytes.extend(b";5");
    number(bytes, b';', index);
}

/// Appends a sign and a number. A `[` begins a sequence.
fn number(bytes: &mut Vec<u8>, sign: u8, number: u8) {
    if sign == b'[' {
        bytes.push(0x1b);
    }
    bytes.push(sign);
    if number >= 100 {
        bytes.push(b'0' + number / 100);
    }
    if number >= 10 {
        bytes.push(b'0' + number / 10 % 10);
    }
    bytes.push(b'0' + number % 10);
}

const MODIFIERS: [(Modifier, u8); 7] = [
    (Modifier::BOLD, 1),
    (Modifier::DIM, 2),
    (Modifier::ITALIC, 3),
    (Modifier::UNDERLINED, 4),
    (Modifier::SLOW_BLINK, 5),
    (Modifier::REVERSED, 7),
    (Modifier::CROSSED_OUT, 9),
];

impl<W: Write> Backend for Screen<W> {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let bytes = &mut self.bytes;
        let mut modifier = Modifier::empty();
        let (mut ink, mut paper) = (Color::Reset, Color::Reset);
        // Where the next character goes by itself.
        let mut next = None;
        for (x, y, cell) in content {
            if next != Some((x, y)) {
                queue!(bytes, cursor::MoveTo(x, y))?;
            }
            next = Some((x + 1, y));
            if cell.modifier != modifier {
                // This also ends the colours.
                number(bytes, b'[', 0);
                bytes.push(b'm');
                for (one, code) in MODIFIERS {
                    if cell.modifier.contains(one) {
                        number(bytes, b'[', code);
                        bytes.push(b'm');
                    }
                }
                modifier = cell.modifier;
                (ink, paper) = (Color::Reset, Color::Reset);
            }
            if self.colored {
                // Nobody sees which ink an empty place has.
                let empty = cell.symbol() == " " && modifier.is_empty();
                if cell.fg != ink && !empty {
                    ink = cell.fg;
                    color(bytes, 38, ink);
                    bytes.push(b'm');
                }
                if cell.bg != paper {
                    paper = cell.bg;
                    color(bytes, 48, paper);
                    bytes.push(b'm');
                }
            }
            bytes.extend(cell.symbol().as_bytes());
        }
        if next.is_some() {
            bytes.extend(b"\x1b[0m");
        }
        Ok(())
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        if !std::mem::replace(&mut self.hidden, true) {
            queue!(self.bytes, cursor::Hide)?;
        }
        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.hidden = false;
        queue!(self.bytes, cursor::Show)
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        self.flush()?;
        let (x, y) = cursor::position()?;
        Ok(Position { x, y })
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        let Position { x, y } = position.into();
        queue!(self.bytes, cursor::MoveTo(x, y))
    }

    fn clear(&mut self) -> io::Result<()> {
        self.clear_region(ClearType::All)
    }

    fn clear_region(&mut self, region: ClearType) -> io::Result<()> {
        let region = match region {
            ClearType::All => terminal::ClearType::All,
            ClearType::AfterCursor => terminal::ClearType::FromCursorDown,
            ClearType::BeforeCursor => terminal::ClearType::FromCursorUp,
            ClearType::CurrentLine => terminal::ClearType::CurrentLine,
            ClearType::UntilNewLine => terminal::ClearType::UntilNewLine,
        };
        queue!(self.bytes, terminal::Clear(region))
    }

    fn size(&self) -> io::Result<Size> {
        let (width, height) = terminal::size()?;
        Ok(Size { width, height })
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        let size = terminal::window_size()?;
        Ok(WindowSize {
            columns_rows: Size::new(size.columns, size.rows),
            pixels: Size::new(size.width, size.height),
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.bytes.is_empty() {
            self.bytes.splice(..0, BEGIN.iter().copied());
            self.bytes.extend(END);
            // Kept even if this fails, or the same would be written again.
            let written = self.out.write_all(&self.bytes);
            self.bytes.clear();
            written?;
        }
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Style;

    fn drawn(cells: &[(u16, u16, Cell)]) -> String {
        let mut screen = Screen {
            colored: true,
            ..Screen::new(Vec::new())
        };
        screen
            .draw(cells.iter().map(|(x, y, cell)| (*x, *y, cell)))
            .unwrap();
        assert!(screen.out.is_empty(), "written before the picture was done");
        screen.flush().unwrap();
        let text = String::from_utf8(screen.out).unwrap();
        let text = text.strip_prefix("\x1b[?2026h").unwrap();
        text.strip_suffix("\x1b[?2026l")
            .unwrap()
            .replace('\x1b', "^")
    }

    fn cell(symbol: &str, style: Style) -> Cell {
        let mut cell = Cell::default();
        cell.set_symbol(symbol).set_style(style);
        cell
    }

    #[test]
    fn only_what_changes_is_written() {
        let red = Style::new().fg(Color::Rgb(255, 0, 9));
        let lit = red.bg(Color::Indexed(42));
        let line = [
            (3, 1, cell("a", red)),
            (4, 1, cell("b", red)),
            (5, 1, cell(" ", Style::new())),
            (6, 1, cell("c", lit)),
            (9, 1, cell("d", Style::new().fg(Color::Red).bold())),
        ];
        assert_eq!(
            drawn(&line),
            "^[2;4H^[38;2;255;0;9mab ^[48;5;42mc^[2;10H^[0m^[1m^[38;5;1md^[0m"
        );
    }

    #[test]
    fn nothing_new_is_nothing_to_write() {
        let mut screen = Screen::new(Vec::new());
        screen.draw(std::iter::empty()).unwrap();
        screen.flush().unwrap();
        assert!(screen.out.is_empty());
    }
}
