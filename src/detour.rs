//! Where the sound of every program goes while the interface is open: to an output
//! of this computer, or only into the recording that is sent to a speaker. How that
//! is done is in `pulse`, `windows` and `macos`.
//!
//! A process of its own holds the change. It puts everything back as soon as this
//! program is gone, for whatever reason: a closed terminal or a crash must not leave
//! the computer silent. If that process is killed as well, the next start puts
//! things right.

#[cfg(any(windows, target_os = "macos"))]
mod passing;
#[cfg(unix)]
mod unix;

#[cfg(target_os = "macos")]
#[path = "detour/macos.rs"]
mod system;
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "detour/pulse.rs"]
mod system;
#[cfg(windows)]
#[path = "detour/windows.rs"]
mod system;

use std::fmt;
use std::fs::{File, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use system::{Error, Held};

/// The hidden command that runs `hold`.
pub const COMMAND: &str = "hold-output";
/// How long the holder of a program that ended just now may still be busy. Short,
/// because the interface waits for this when it is opened a second time.
const HANDOVER: Duration = Duration::from_millis(500);
/// How often to try to switch back, and how long to wait in between.
const ATTEMPTS: u32 = 3;
const PAUSE: Duration = Duration::from_millis(300);
const READY: &str = "ready";
/// What the holder is asked for, one per line.
const TO: &str = "to ";
const AWAY: &str = "away";

#[derive(Debug)]
pub struct Failure(String);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot switch the computer's output: {}", self.0)
    }
}

impl std::error::Error for Failure {}

/// While this lives, the sound goes where this leads it.
pub struct Detour {
    holder: Child,
    /// The holder ends when this is closed, also by the death of this process.
    line: Option<ChildStdin>,
    answers: Option<BufReader<ChildStdout>>,
}

impl Detour {
    /// The sound goes to the output that was the default one until told otherwise.
    /// `program` is this program's own file.
    pub fn start(program: &Path) -> Result<Self, Failure> {
        let failed = |error: io::Error| Failure(error.to_string());
        let mut command = Command::new(program);
        system::detach(&mut command);
        let mut holder = command
            .arg(COMMAND)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(failed)?;
        let line = holder.stdin.take();
        let answers = holder.stdout.take().map(BufReader::new);
        let mut this = Self {
            holder,
            line,
            answers,
        };
        this.answer()?;
        Ok(this)
    }

    /// Passes the sound on to the named output, or without a name to the one that
    /// was the default before. Returns the name of the output it is.
    pub fn pass_to(&mut self, sink: Option<&str>) -> Result<String, Failure> {
        self.ask(&format!("{TO}{}", sink.unwrap_or_default()))
    }

    /// Keeps the sound from every output of this computer. It can be recorded.
    pub fn keep(&mut self) -> Result<(), Failure> {
        self.ask(AWAY).map(|_| ())
    }

    fn ask(&mut self, wish: &str) -> Result<String, Failure> {
        if let Some(line) = &mut self.line {
            writeln!(line, "{wish}").map_err(|error| Failure(error.to_string()))?;
        }
        self.answer()
    }

    fn answer(&mut self) -> Result<String, Failure> {
        let mut text = String::new();
        if let Some(answers) = &mut self.answers {
            answers
                .read_line(&mut text)
                .map_err(|error| Failure(error.to_string()))?;
        }
        let text = text.trim_end();
        match text.strip_prefix(READY) {
            Some(name) => Ok(name.trim_start().to_owned()),
            None if text.is_empty() => Err(Failure("the helper process ended".into())),
            None => Err(Failure(text.to_owned())),
        }
    }
}

impl Drop for Detour {
    fn drop(&mut self) {
        self.line = None;
        // It gives up on its own if the service does not answer.
        let done = self.holder.wait().is_ok_and(|status| status.success());
        if !done {
            // Somebody ended it, or the service was busy.
            let _ = recover();
        }
    }
}

/// The holder: switches, says so on `out`, does what `line` asks for, and switches
/// back when that ends or when it is told to quit itself.
pub fn hold(line: impl Read + Send + 'static, out: &mut dyn Write) -> io::Result<()> {
    let (sender, wishes) = channel();
    let quitting = sender.clone();
    system::when_told_to_quit(move || drop(quitting.send(None)))?;
    let claim = match Claim::wait() {
        Ok(Some(claim)) => claim,
        Ok(None) => return writeln!(out, "another ad-hoc-tunes is open"),
        Err(error) => return writeln!(out, "{error}"),
    };
    let mut held = match Held::new(claim) {
        Ok(held) => held,
        Err(error) => return writeln!(out, "{error}"),
    };
    // Even if nobody listens any more, the end has to be waited for and undone.
    let _ = writeln!(out, "{READY}").and_then(|()| out.flush());
    thread::spawn(move || {
        for wish in BufReader::new(line).lines().map_while(Result::ok) {
            let _ = sender.send(Some(wish));
        }
        let _ = sender.send(None);
    });
    loop {
        let wish = match wishes.recv_timeout(system::LOOK) {
            Ok(Some(wish)) => wish,
            Err(RecvTimeoutError::Timeout) => {
                held.look();
                continue;
            }
            Ok(None) | Err(RecvTimeoutError::Disconnected) => break,
        };
        let done = match wish.strip_prefix(TO) {
            Some(sink) => held.pass_to(sink),
            None => held.keep().map(|()| String::new()),
        };
        let _ = match done {
            Ok(sink) => writeln!(out, "{READY} {sink}"),
            Err(error) => writeln!(out, "{error}"),
        }
        .and_then(|()| out.flush());
    }
    let mut result = held.release();
    for _ in 1..ATTEMPTS {
        if result.is_ok() {
            break;
        }
        thread::sleep(PAUSE);
        result = held.release();
    }
    result.map_err(io::Error::other)
}

/// Puts things right if a holder was killed before it could. Does nothing while one
/// is at work. Returns whether there was something to do.
pub fn recover() -> Result<bool, Error> {
    match Claim::take()? {
        Some(mut claim) => system::clear(&mut claim),
        None => Ok(false),
    }
}

/// The right to change where the sound goes, and a note of how to undo it. The system
/// takes the right back from a process that dies, so a change that nobody has a claim
/// to was left behind.
#[cfg_attr(
    target_os = "macos",
    expect(dead_code, reason = "there is nothing to note, only to lock")
)]
struct Claim(File);

impl Claim {
    fn take() -> Result<Option<Self>, Error> {
        let path = system::claim_file()?;
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    /// `None` if another holder is at work and does not end soon.
    fn wait() -> Result<Option<Self>, Error> {
        let until = Instant::now() + HANDOVER;
        loop {
            let claim = Self::take()?;
            if claim.is_some() || Instant::now() > until {
                return Ok(claim);
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl Claim {
    /// What whoever had the claim last has noted. Empty if everything was undone.
    fn noted(&mut self) -> io::Result<Vec<u8>> {
        let mut note = Vec::new();
        io::Seek::rewind(&mut self.0)?;
        self.0.read_to_end(&mut note)?;
        Ok(note)
    }

    fn note(&mut self, note: &[u8]) -> io::Result<()> {
        self.0.set_len(0)?;
        io::Seek::rewind(&mut self.0)?;
        self.0.write_all(note)
    }
}
