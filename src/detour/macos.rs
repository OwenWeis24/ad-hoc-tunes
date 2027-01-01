//! macOS can record the programs and keep their sound from every output at the same
//! time. So nothing is changed while the default output is the chosen one. Otherwise
//! such a recording goes on, and a thread plays it on the chosen output, if there is one.
//!
//! macOS ends that with this process, however it dies. Nothing can be left behind.

use std::path::PathBuf;
use std::time::Duration;

use super::Claim;
use super::passing::Passing;
use crate::domain::SampleRate;
use crate::macaudio::{Endpoint, Loopback, Others, Passer, folder};

pub use super::unix::{detach, when_told_to_quit};
pub use crate::macaudio::Error;

/// How often to look whether the user has made another output the default one.
pub const LOOK: Duration = Duration::from_millis(250);
/// The file that `Claim` locks. It stays empty.
const CLAIM: &str = "output";

pub fn claim_file() -> Result<PathBuf, Error> {
    Ok(folder()?.join(CLAIM))
}

pub fn clear(_: &mut Claim) -> Result<bool, Error> {
    Ok(false)
}

/// Where the sound should go.
enum Wish {
    /// The output with this name, or else the default one.
    Output(String),
    Nowhere,
}

/// What becomes of the sound of the programs.
enum State {
    /// They play as if this program were not there.
    Untouched,
    Passed(Passing),
    /// Nobody reads this recording. It is there for its mute.
    Silent(#[expect(dead_code, reason = "it mutes until it is dropped")] Loopback),
}

pub struct Held {
    _claim: Claim,
    wish: Wish,
    /// The default output for which `wish` was last fulfilled.
    default: String,
    state: State,
    _passer: Passer,
}

impl Held {
    pub fn new(claim: Claim) -> Result<Self, Error> {
        Ok(Self {
            _claim: claim,
            wish: Wish::Output(String::new()),
            // Asked for first: with that, macOS knows this process, and can leave it
            // out of recordings.
            default: Endpoint::current()?.id()?,
            state: State::Untouched,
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
        let broken = matches!(&self.state, State::Passed(passing) if passing.has_ended());
        if !same || broken {
            // Tried again next time.
            let _ = self.fulfil();
        }
    }

    pub fn release(&mut self) -> Result<(), Error> {
        self.state = State::Untouched;
        Ok(())
    }

    /// Returns the name of the output that is heard. The old state ends only after the
    /// new one has begun, so that nothing is heard in between where it should not be.
    fn fulfil(&mut self) -> Result<String, Error> {
        let default = Endpoint::current()?.id()?;
        let (state, target) = match &self.wish {
            Wish::Nowhere => {
                let rate = SampleRate::CD;
                (State::Silent(others(rate)?), String::new())
            }
            Wish::Output(wanted) if wanted.is_empty() || *wanted == default => {
                (State::Untouched, default.clone())
            }
            Wish::Output(wanted) => match Passing::start(wanted.clone(), others) {
                Ok(passing) => (State::Passed(passing), wanted.clone()),
                Err(Error::NotAllowed) => {
                    self.state = State::Untouched;
                    return Err(Error::NotAllowed);
                }
                Err(_) => (State::Untouched, default.clone()),
            },
        };
        self.state = state;
        self.default = default;
        Ok(target)
    }
}

/// What every program but this one plays, and then not on its own output.
fn others(rate: SampleRate) -> Result<Loopback, Error> {
    Loopback::listen(Some(std::process::id()), rate, Others::Muted)
}
