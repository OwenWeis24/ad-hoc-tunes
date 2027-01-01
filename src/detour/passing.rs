//! Plays on one output of this computer what the programs play, for Windows and macOS.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::audio::Frame;
use crate::domain::SampleRate;
#[cfg(target_os = "macos")]
use crate::macaudio as sound;
#[cfg(windows)]
use crate::winaudio as sound;
use sound::{Endpoint, Error, Loopback, Playback};

/// The usual rate of Windows and macOS.
const RATE: u32 = 48_000;
/// How often sound is passed on, and how much is kept in hand for that, in frames.
const TICK: Duration = Duration::from_millis(5);
const LEAD: usize = RATE as usize / 50;
/// More than this is late, because the two outputs do not run equally fast.
const MOST: usize = RATE as usize / 10;
const BUFFER: Duration = Duration::from_millis(100);

/// Starts the recording, on the thread that will read it.
type Listen = fn(SampleRate) -> Result<Loopback, Error>;

/// Plays on one output what every other program plays, until it is dropped.
pub struct Passing {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Passing {
    /// Plays on the output `to` what `listen` records.
    pub fn start(to: String, listen: Listen) -> Result<Self, Error> {
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, opened) = channel();
        let stopped = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let open = || {
                let rate = SampleRate::new(RATE).unwrap_or(SampleRate::CD);
                let target = Playback::open(Some(&Endpoint::find(&to)?), rate, BUFFER)?;
                target.start()?;
                Ok((listen(rate)?, target))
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

    pub fn has_ended(&self) -> bool {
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
