//! Windows has no outputs made by programs, so every program goes on playing into the
//! default one. It is muted when the sound belongs elsewhere: a recording of the
//! programs does not notice that. A thread here makes one for another output of this
//! computer.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use super::Claim;
use super::passing::Passing;
use crate::domain::SampleRate;
use crate::winaudio::{Endpoint, Loopback, Passer, folder};

pub use crate::winaudio::Error;

/// How often to look whether the user has made another output the default one.
pub const LOOK: Duration = Duration::from_millis(250);
/// The file that `Claim` locks. It names the outputs that are muted, one per line.
const CLAIM: &str = "output";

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
            Wish::Output(wanted) if *wanted != default => {
                match Passing::start(wanted.clone(), others) {
                    Ok(passing) => {
                        self.passing = Some(passing);
                        wanted.clone()
                    }
                    Err(_) => default.clone(),
                }
            }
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

/// What every program but this one plays.
fn others(rate: SampleRate) -> Result<Loopback, Error> {
    Loopback::open(Some(std::process::id()), rate)
}
