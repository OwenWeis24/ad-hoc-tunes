//! Finds out which background the terminal has.

use std::io;
use std::time::{Duration, Instant};

use crate::visual::Terminal;

/// Asks for the background colour, and then for something that every terminal
/// answers, so that one without an answer to the first is noticed at once.
const QUESTION: &[u8] = b"\x1b]11;?\x1b\\\x1b[c";
const PATIENCE: Duration = Duration::from_millis(800);

/// Must be called in raw mode, and before anything else reads keys. Dark if the
/// terminal does not tell.
pub fn look() -> Terminal {
    let answer = ask().unwrap_or_default();
    if let Some(color) = parse(&answer) {
        return Terminal {
            light: is_light(color),
            color: Some(color),
        };
    }
    let variable = std::env::var("COLORFGBG").ok();
    Terminal {
        light: variable.and_then(|value| from_variable(&value)) == Some(true),
        color: None,
    }
}

#[cfg(unix)]
fn ask() -> io::Result<String> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::fs::File;
    use std::io::{Read, Write};

    let mut terminal = File::options().read(true).write(true).open("/dev/tty")?;
    terminal.write_all(QUESTION)?;
    let until = Instant::now() + PATIENCE;
    let mut answer = Vec::new();
    while !is_complete(&answer) {
        let left = until.saturating_duration_since(Instant::now());
        let left = Timespec {
            tv_sec: 0,
            tv_nsec: left.subsec_nanos().into(),
        };
        let mut waiting = [PollFd::new(&terminal, PollFlags::IN)];
        if poll(&mut waiting, Some(&left))? == 0 {
            break;
        }
        let mut block = [0; 64];
        let count = terminal.read(&mut block)?;
        if count == 0 {
            break;
        }
        answer.extend_from_slice(&block[..count]);
    }
    Ok(String::from_utf8_lossy(&answer).into_owned())
}

/// The console of Windows passes the answer on as if it were typed.
#[cfg(windows)]
fn ask() -> io::Result<String> {
    use crossterm_winapi::{Console, Handle, InputRecord};
    use std::io::Write;

    let typed = Console::from(Handle::current_in_handle()?);
    let mut terminal = io::stdout();
    terminal.write_all(QUESTION)?;
    terminal.flush()?;
    let until = Instant::now() + PATIENCE;
    let mut answer = Vec::new();
    while !is_complete(&answer) && Instant::now() < until {
        for record in typed.read_console_input()? {
            if let InputRecord::KeyEvent(key) = record
                && key.key_down
                && let Ok(byte @ 1..) = u8::try_from(key.u_char)
            {
                answer.push(byte);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(String::from_utf8_lossy(&answer).into_owned())
}

/// The last answer looks like `ESC [ ? 6 2 ; 2 2 c`.
fn is_complete(answer: &[u8]) -> bool {
    let start = answer.windows(3).position(|part| part == b"\x1b[?");
    start.is_some_and(|start| answer[start..].contains(&b'c'))
}

/// `rgb:ffff/ffff/dddd`, with one to four digits for each part.
fn parse(answer: &str) -> Option<(u8, u8, u8)> {
    let colour = answer.split_once("]11;rgb:")?.1;
    let parts: Vec<f32> = colour
        .split(|c: char| c != '/' && !c.is_ascii_hexdigit())
        .next()?
        .split('/')
        .map(|part| {
            let most = 16f32.powi(i32::try_from(part.len()).ok()?) - 1.0;
            Some(f32::from(u16::from_str_radix(part, 16).ok()?) / most)
        })
        .collect::<Option<_>>()?;
    let [red, green, blue] = parts[..] else {
        return None;
    };
    let byte = |part: f32| (part * 255.0).round() as u8;
    Some((byte(red), byte(green), byte(blue)))
}

fn is_light((red, green, blue): (u8, u8, u8)) -> bool {
    0.3 * f32::from(red) + 0.59 * f32::from(green) + 0.11 * f32::from(blue) > 127.5
}

/// Some terminals set `COLORFGBG` to numbers of colours, as in `0;15`.
fn from_variable(value: &str) -> Option<bool> {
    let background: u8 = value.rsplit(';').next()?.parse().ok()?;
    Some(background == 7 || background == 15)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_of_terminals() {
        let end = "\x1b\\\x1b[?62;22c";
        for (colour, light) in [
            ("ffff/ffff/ffff", Some(true)),
            ("fd/f6/e3", Some(true)),
            ("0000/2b2b/3636", Some(false)),
            ("1e1e/1e1e", None),
            ("", None),
        ] {
            assert_eq!(
                parse(&format!("\x1b]11;rgb:{colour}{end}")).map(is_light),
                light,
                "{colour}"
            );
        }
        let color = parse("\x1b]11;rgb:2828/2a2a/3636\x07");
        assert_eq!(color, Some((0x28, 0x2a, 0x36)));
        assert_eq!(parse("\x1b[?62;22c"), None);
        assert!(is_complete(b"\x1b]11;rgb:cc/cc/cc\x07\x1b[?6c"));
        // The c is part of the colour.
        assert!(!is_complete(b"\x1b]11;rgb:cc/cc/cc\x07"));
        assert_eq!(from_variable("0;default;15"), Some(true));
        assert_eq!(from_variable("15;0"), Some(false));
        assert_eq!(from_variable("x"), None);
    }
}
