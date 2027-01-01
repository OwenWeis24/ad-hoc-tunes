//! Plays through Windows or macOS, which are asked regularly whether there is room for
//! more.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

use super::{BUFFER, Mix, Shared, Sink, Volume, lock};
#[cfg(target_os = "macos")]
use crate::macaudio as sound;
#[cfg(windows)]
use crate::winaudio as sound;
use sound::{Endpoint, Playback};

pub use sound::{Error, Service, service};

/// Programs are recorded before the volume of the output.
pub const VOLUME_REACHES_SPEAKERS: bool = false;

/// How often the buffer is filled and the time is read.
const TICK: Duration = Duration::from_millis(20);
/// The clock may stop a little early. The end is then this long after the last audio.
const LAST: Duration = Duration::from_millis(300);

/// Every output that can play now.
pub fn sinks(_: &Service) -> Result<Vec<Sink>, Error> {
    let default = Endpoint::current().and_then(|output| output.id()).ok();
    let sink = |output: &Endpoint| {
        let name = output.id()?;
        Ok(Sink {
            is_default: default.as_ref() == Some(&name),
            description: output.name()?,
            name,
        })
    };
    Endpoint::all()?.iter().map(sink).collect()
}

fn find(sink: Option<&str>) -> Result<Endpoint, Error> {
    sink.map_or_else(Endpoint::current, Endpoint::find)
}

/// Changes the volume of the named output, or of the default one, by some percent,
/// and returns what it is then. 0 only looks. Turning it up ends a mute.
pub fn change_volume(_: &Service, sink: Option<&str>, by: i32) -> Result<Volume, Error> {
    let output = find(sink)?;
    let before = (output.volume()? * 100.0).round() as i32;
    let mut muted = output.is_muted()?;
    let after = before.saturating_add(by).clamp(0, 100);
    if by != 0 {
        output.set_volume(after as f32 / 100.0)?;
        if muted && by > 0 {
            output.set_muted(false)?;
            muted = false;
        }
    }
    let percent = u8::try_from(after).unwrap_or(100);
    Ok(Volume { percent, muted })
}

/// What controls the stream from outside its thread.
pub struct Remote {
    paused: Arc<AtomicBool>,
    thread: Thread,
}

impl Remote {
    pub fn set_paused(&self, paused: bool) -> Result<(), Error> {
        self.paused.store(paused, Ordering::Release);
        self.thread.unpark();
        Ok(())
    }

    /// The thread reads the time by itself.
    pub fn look(&self) {}

    pub fn end(&self) {
        self.thread.unpark();
    }
}

pub fn ended_early() -> Error {
    Error::Ended
}

pub fn start(
    _: &Service,
    sink: Option<&str>,
    mix: Mix,
    shared: &Arc<Shared>,
) -> Result<(Remote, JoinHandle<()>), Error> {
    let sink = sink.map(str::to_owned);
    let paused = Arc::new(AtomicBool::new(false));
    let (sender, opened) = channel();
    let thread = thread::spawn({
        let (shared, paused) = (Arc::clone(shared), Arc::clone(&paused));
        move || {
            let output = sink.as_deref().map(Endpoint::find).transpose();
            let stream =
                output.and_then(|output| Playback::open(output.as_ref(), mix.rate, BUFFER));
            match stream {
                Ok(stream) => {
                    let _ = sender.send(None);
                    if let Err(error) = run(stream, mix, &paused, &shared) {
                        *lock(&shared.failure) = Some(error);
                    }
                }
                Err(error) => drop(sender.send(Some(error))),
            }
        }
    });
    if let Some(error) = opened.recv().ok().flatten() {
        return Err(error);
    }
    let remote = Remote {
        paused,
        thread: thread.thread().clone(),
    };
    Ok((remote, thread))
}

fn run(
    mut stream: Playback,
    mut mix: Mix,
    paused: &AtomicBool,
    shared: &Shared,
) -> Result<(), Error> {
    let mut over = false;
    let mut running = false;
    let mut empty: Option<Instant> = None;
    loop {
        while !over {
            if shared.stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let room = stream.room()?;
            if room == 0 {
                break;
            }
            match mix.next(room, shared) {
                Some(block) => stream.write(&block)?,
                None => over = true,
            }
        }
        if shared.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let wanted = !paused.load(Ordering::Acquire);
        if wanted != running {
            if wanted {
                stream.start()?;
            } else {
                stream.stop()?;
            }
            running = wanted;
        }
        if running {
            let heard = stream.played()?;
            {
                let mut clock = lock(&shared.clock);
                // `Output` stops the clock after it has set this.
                if !paused.load(Ordering::Acquire) {
                    clock.heard = clock.heard.max(heard);
                    clock.at = Instant::now();
                    clock.running = heard > 0.0;
                }
            }
            if over && stream.queued()? == 0 {
                let all = lock(&shared.sent).total as f64 / f64::from(mix.rate.hz());
                if heard >= all || empty.get_or_insert_with(Instant::now).elapsed() > LAST {
                    shared.finished.store(true, Ordering::Release);
                    return Ok(());
                }
            }
        }
        thread::park_timeout(TICK);
    }
}
