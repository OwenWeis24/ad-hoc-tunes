//! Records what the computer plays. What is the same on every system is here;
//! `pulse` holds what talks to the sound service of Linux, and `mixed` to those of
//! Windows and macOS.
//!
//! One thread reads the sound into the ring and never waits for the other side:
//! what does not fit is dropped and counted.

#[cfg(all(unix, not(target_os = "macos")))]
#[path = "capture/pulse.rs"]
mod system;
#[cfg(any(windows, target_os = "macos"))]
#[path = "capture/mixed.rs"]
mod system;

use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::audio::{Frame, FrameReader, FrameWriter, frame_ring};
use crate::domain::SampleRate;

use system::Recording;
pub use system::{Error, Service, service};

/// How long the audio service may be away, for example while it restarts.
const PATIENCE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(50);

/// A running recording. Dropping it ends it.
pub struct Capture {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    stop: Arc<AtomicBool>,
    dropped: AtomicU64,
    output: Mutex<String>,
    failure: Mutex<Option<Error>>,
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Queues what fits.
    fn write(&self, writer: &mut FrameWriter, frames: &[Frame]) {
        let dropped = frames.len() - writer.write(frames);
        self.dropped.fetch_add(dropped as u64, Ordering::Relaxed);
    }
}

impl Capture {
    /// Records the default output, and follows it when the user picks another.
    /// The service converts to `rate` and stereo.
    pub fn start(
        service: &Service,
        rate: SampleRate,
        capacity: NonZeroUsize,
    ) -> Result<(Self, FrameReader), Error> {
        let shared = Arc::new(Shared::default());
        let (writer, reader) = frame_ring(capacity);
        let (sender, opened) = channel();
        let thread = thread::spawn({
            let (service, shared) = (service.clone(), Arc::clone(&shared));
            // Opened here, because Windows ties a recording to its thread.
            move || match Recording::open(&service, rate, &shared) {
                Ok(recording) => {
                    let _ = sender.send(None);
                    if let Err(error) = record(recording, writer, &service, rate, &shared) {
                        *lock(&shared.failure) = Some(error);
                    }
                }
                Err(error) => drop(sender.send(Some(error))),
            }
        });
        let capture = Self {
            shared,
            thread: Some(thread),
        };
        match opened.recv().ok().flatten() {
            Some(error) => Err(error),
            None => Ok((capture, reader)),
        }
    }

    /// The name of the output that is being recorded.
    pub fn output(&self) -> String {
        lock(&self.shared.output).clone()
    }

    /// Why the recording ended, once.
    pub fn failure(&self) -> Option<Error> {
        lock(&self.shared.failure).take()
    }

    /// Frames that did not fit into the ring.
    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Records until told to stop, starting over when the default output changes or
/// the service goes away for a moment.
fn record(
    mut recording: Recording,
    mut writer: FrameWriter,
    service: &Service,
    rate: SampleRate,
    shared: &Arc<Shared>,
) -> Result<(), Error> {
    loop {
        let _ = recording.run(&mut writer, shared);
        let lost = Instant::now();
        recording = loop {
            if shared.stopped() {
                return Ok(());
            }
            match Recording::open(service, rate, shared) {
                Ok(recording) => break recording,
                Err(error) if lost.elapsed() > PATIENCE => return Err(error),
                Err(_) => thread::sleep(RETRY),
            }
        };
    }
}
