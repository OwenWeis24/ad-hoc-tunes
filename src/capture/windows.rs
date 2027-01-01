//! Records through WASAPI, which can record what the programs play ("loopback").

use std::thread;
use std::time::{Duration, Instant};

use super::{Shared, lock};
use crate::audio::FrameWriter;
use crate::domain::SampleRate;
use crate::winaudio::{Endpoint, Loopback, Passer};

pub use crate::winaudio::{Error, Service, service};

/// How often recorded sound is fetched, and how often to look for changes.
const TICK: Duration = Duration::from_millis(10);
const LOOK: Duration = Duration::from_millis(250);

/// The recording of every output at once. It only names the default one.
pub struct Recording {
    loopback: Loopback,
    passer: Option<u32>,
}

impl Recording {
    pub fn open(_: &Service, rate: SampleRate, shared: &Shared) -> Result<Self, Error> {
        *lock(&shared.output) = Endpoint::current()?.name()?;
        let passer = Passer::current();
        Ok(Self {
            loopback: Loopback::open(passer, rate)?,
            passer,
        })
    }

    /// Queues audio until another process passes sound on. Any other end is an error.
    pub fn run(&mut self, writer: &mut FrameWriter, shared: &Shared) -> Result<(), Error> {
        let mut frames = Vec::new();
        let mut looked = Instant::now();
        while !shared.stopped() {
            frames.clear();
            self.loopback.read(&mut frames)?;
            shared.write(writer, &frames);
            if looked.elapsed() > LOOK {
                looked = Instant::now();
                if Passer::current() != self.passer {
                    return Ok(());
                }
                let output = Endpoint::current()?.name()?;
                *lock(&shared.output) = output;
            }
            thread::sleep(TICK);
        }
        Ok(())
    }
}
