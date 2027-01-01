//! Windows has no outputs made by programs, so every program goes on playing into the
//! default one. It is muted when the sound belongs elsewhere: a recording of the
//! programs does not notice that. A thread here makes one for another output of this
//! computer.

use std::collections::VecDeque;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::Claim;
use crate::audio::Frame;
use crate::domain::SampleRate;
use crate::winaudio::{Endpoint, Loopback, Passer, Playback, folder};

pub use crate::winaudio::Error;

/// How often to look whether the user has made another output the default one.
pub const LOOK: Duration = Duration::from_millis(250);
/// The file that `Claim` locks. It names the outputs that are muted, one per line.
const CLAIM: &str = "output";

/// The usual rate of Windows.
const RATE: u32 = 48_000;
/// How often sound is passed on, and how much is kept in hand for that, in frames.
const TICK: Duration = Duration::from_millis(5);
const LEAD: usize = RATE as usize / 50;
/// More than this is late, because the two outputs do not run equally fast.
const MOST: usize = RATE as usize / 10;
const BUFFER: Duration = Duration::from_millis(100);

/// From `windows::Win32::System::Threading`: a console of its own that nobody sees,
/// and no Ctrl-C. A closed terminal does not end the holder then.
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0200;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn claim_file() -> Result<PathBuf, Error> {
    Ok(folder()?.join(CLAIM))
}

pub fn detach(holder: &mut Command) {
    holder.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

/// Windows ends a process without a word. The next start puts things right.
pub fn when_told_to_quit(_: impl FnOnce() + Send + 'static) -> io::Result<()> {
    Ok(())
}

fn muted(claim: &mut Claim) -> Result<Vec<String>, Error> {
    let note = String::from_utf8_lossy(&claim.noted()?).into_owned();
    Ok(note.lines().map(str::to_owned).collect())
}

/// Ends every mute that was made here, except that of one output.
fn unmute_all_but(claim: &mut Claim, kept: Option<&str>) -> Result<bool, Error> {
    let muted = muted(claim)?;
    let mut left = Vec::new();
    for id in &muted {
        let is_kept = Some(id.as_str()) == kept;
        // One that is unplugged gets its sound back another time.
        if is_kept
            || Endpoint::find(id)
                .and_then(|output| output.set_muted(false))
                .is_err()
        {
            left.push(id.as_str());
        }
    }
    if left.len() < muted.len() {
        claim.note(left.join("\n").as_bytes())?;
    }
    Ok(left.len() < muted.len())
}

/// Ends every mute that was left behind.
pub fn clear(claim: &mut Claim) -> Result<bool, Error> {
    unmute_all_but(claim, None)
}

/// Where the sound should go.
enum Wish {
    /// The output with this name, or else the default one.
    Output(String),
    Nowhere,
}

pub struct Held {
    claim: Claim,
    wish: Wish,
    /// The default output for which `wish` was last fulfilled.
    default: String,
    passing: Option<Passing>,
    _passer: Passer,
}

impl Held {
    pub fn new(mut claim: Claim) -> Result<Self, Error> {
        clear(&mut claim)?;
        Ok(Self {
            claim,
            wish: Wish::Output(String::new()),
            default: String::new(),
            passing: None,
            _passer: Passer::new()?,
        })
    }

    /// Without a name, or if there is no such output any more, it is the default one.
    pub fn pass_to(&mut self, wanted: &str) -> Result<String, Error> {
        self.wish = Wish::Output(wanted.to_owned());
        self.fulfil()
    }

    pub fn keep(&mut self) -> Result<(), Error> {
        self.wish = Wish::Nowhere;
        self.fulfil().map(|_| ())
    }

    /// Follows the default output, and replaces an output that is gone.
    pub fn look(&mut self) {
        let same = Endpoint::current()
            .and_then(|output| output.id())
            .is_ok_and(|id| id == self.default);
        let broken = self.passing.as_ref().is_some_and(Passing::has_ended);
        if !same || broken {
            // Tried again next time.
            let _ = self.fulfil();
        }
    }

    pub fn release(&mut self) -> Result<(), Error> {
        self.passing = None;
        clear(&mut self.claim).map(|_| ())
    }

    /// Returns the name of the output that is heard.
    fn fulfil(&mut self) -> Result<String, Error> {
        let output = Endpoint::current()?;
        let default = output.id()?;
        self.passing = None;
        let target = match &self.wish {
            Wish::Output(wanted) if *wanted != default => match Passing::start(wanted.clone()) {
                Ok(passing) => {
                    self.passing = Some(passing);
                    wanted.clone()
                }
                Err(_) => default.clone(),
            },
            Wish::Output(_) => default.clone(),
            Wish::Nowhere => String::new(),
        };
        if target == default {
            unmute_all_but(&mut self.claim, None)?;
        } else {
            self.mute(&output, &default)?;
        }
        self.default = default;
        Ok(target)
    }

    /// A mute that the user made is not ours to end.
    fn mute(&mut self, output: &Endpoint, id: &str) -> Result<(), Error> {
        unmute_all_but(&mut self.claim, Some(id))?;
        if !output.is_muted()? {
            let mut muted = muted(&mut self.claim)?;
            if !muted.iter().any(|known| known == id) {
                muted.push(id.to_owned());
                // First, in case this process is killed in between.
                self.claim.note(muted.join("\n").as_bytes())?;
            }
            output.set_muted(true)?;
        }
        Ok(())
    }
}

/// Plays on one output what every other program plays, until it is dropped.
struct Passing {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Passing {
    fn start(to: String) -> Result<Self, Error> {
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, opened) = channel();
        let stopped = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let open = || {
                let rate = SampleRate::new(RATE).unwrap_or(SampleRate::CD);
                let target = Playback::open(Some(&Endpoint::find(&to)?), rate, BUFFER)?;
                target.start()?;
                Ok((Loopback::open(Some(std::process::id()), rate)?, target))
            };
            match open() {
                Ok((source, target)) => {
                    let _ = sender.send(None);
                    // An end shows in `has_ended`.
                    let _ = pass(source, target, &stopped);
                }
                Err(error) => drop(sender.send(Some(error))),
            }
        });
        let passing = Self {
            stop,
            thread: Some(thread),
        };
        match opened.recv().ok().flatten() {
            Some(error) => Err(error),
            None => Ok(passing),
        }
    }

    fn has_ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Passing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn pass(mut source: Loopback, mut target: Playback, stop: &AtomicBool) -> Result<(), Error> {
    let mut fresh = Vec::new();
    let mut waiting = VecDeque::new();
    while !stop.load(Ordering::Acquire) {
        source.read(&mut fresh)?;
        let queued = target.queued()?;
        if queued == 0 && !fresh.is_empty() {
            // The start, or too late: the next ones should not be.
            waiting.extend([Frame::SILENCE; LEAD]);
        }
        waiting.extend(fresh.drain(..));
        if queued + waiting.len() > MOST {
            let late = queued + waiting.len() - LEAD;
            waiting.drain(..late.min(waiting.len()));
        }
        let count = waiting.len().min(target.room()?);
        let block: Vec<Frame> = waiting.drain(..count).collect();
        target.write(&block)?;
        thread::sleep(TICK);
    }
    Ok(())
}
