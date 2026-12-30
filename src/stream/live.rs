use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::wav::{longest_wav, wav_header};
use crate::audio::{Frame, FrameReader};
use crate::domain::SampleRate;

const BLOCK: usize = 480;
/// How often an empty ring is looked at.
const TICK: Duration = Duration::from_millis(10);
/// A source that is quiet for longer than this gets silence in its place, so that
/// the speaker does not run dry. Larger than any normal gap between deliveries.
const STALL: Duration = Duration::from_millis(200);
/// How far the queue may fall behind beyond the chosen buffer.
const SLACK: Duration = Duration::from_millis(250);

/// Live audio as an endless WAV body. It holds the delay steady: what a slow
/// receiver did not take in time is dropped, and what the source did not deliver
/// becomes silence. Both are counted.
pub struct LiveSource {
    reader: Mutex<FrameReader>,
    rate: SampleRate,
    buffer: usize,
    limit: usize,
    /// Counts requests. The last one gets the audio.
    requests: AtomicU64,
    late: AtomicU64,
    padded: AtomicU64,
    heard: AtomicBool,
    /// A moment, and the place in the stream of what was recorded just then.
    mark: Mutex<Option<(Instant, u64)>>,
}

impl LiveSource {
    /// Every stream begins with `buffer` of silence, sent at once. The speaker can
    /// then start early and has that much in hand when the network hesitates.
    pub fn new(reader: FrameReader, rate: SampleRate, buffer: Duration) -> Self {
        Self {
            reader: Mutex::new(reader),
            rate,
            buffer: frames(rate, buffer),
            limit: frames(rate, buffer + SLACK),
            requests: AtomicU64::new(0),
            late: AtomicU64::new(0),
            padded: AtomicU64::new(0),
            heard: AtomicBool::new(false),
            mark: Mutex::new(None),
        }
    }

    /// The ring size that suits `new`: enough to notice falling behind.
    pub fn ring_frames(rate: SampleRate, buffer: Duration) -> usize {
        2 * frames(rate, buffer + SLACK)
    }

    /// Audio dropped because the receiver was too slow.
    pub fn late(&self) -> Duration {
        self.time(&self.late)
    }

    /// Silence sent because the source delivered nothing.
    pub fn padded(&self) -> Duration {
        self.time(&self.padded)
    }

    /// Whether anything but silence was sent since the last call.
    pub fn take_heard(&self) -> bool {
        self.heard.swap(false, Ordering::Relaxed)
    }

    /// How long after the computer the receiver plays, if it played the first
    /// byte of the last stream at `zero`.
    pub fn delay(&self, zero: Instant) -> Option<Duration> {
        let (recorded, place) = (*self.lock_mark())?;
        let place = Duration::from_secs_f64(place as f64 / f64::from(self.rate.hz()));
        Some((zero + place).saturating_duration_since(recorded))
    }

    fn lock_mark(&self) -> MutexGuard<'_, Option<(Instant, u64)>> {
        self.mark.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn time(&self, frames: &AtomicU64) -> Duration {
        let frames = frames.load(Ordering::Relaxed);
        Duration::from_secs_f64(frames as f64 / f64::from(self.rate.hz()))
    }

    /// Writes from now until the WAV is full, the receiver leaves, or it asks again.
    pub fn write(&self, out: &mut dyn Write) -> io::Result<()> {
        let request = self.requests.fetch_add(1, Ordering::AcqRel) + 1;
        let mut reader = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        let mut left = longest_wav();
        let header = wav_header(self.rate, left).map_err(io::Error::other)?;
        out.write_all(&header)?;
        send_silence(out, self.buffer, &mut left)?;
        // From before this stream.
        let _ = reader.skip(usize::MAX);
        *self.lock_mark() = None;

        let mut block = [Frame::SILENCE; BLOCK];
        let mut delivered = Instant::now();
        let mut padded = 0;
        while left > 0 {
            if self.requests.load(Ordering::Acquire) != request {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            let mut excess = reader.queued().saturating_sub(self.limit);
            if padded > 0 && reader.queued() > 0 {
                // Silence already took the place of the oldest of these.
                excess = excess.max(padded.min(reader.queued().saturating_sub(BLOCK)));
                padded = 0;
            }
            let late = reader.skip(excess);
            self.late.fetch_add(late as u64, Ordering::Relaxed);

            let wanted = BLOCK.min(usize::try_from(left).unwrap_or(BLOCK));
            let count = reader.read(&mut block[..wanted]);
            if count > 0 {
                let sent = longest_wav() - left;
                let ahead = count + reader.queued();
                *self.lock_mark() = Some((Instant::now(), sent + ahead as u64));
                if block[..count].iter().any(|frame| *frame != Frame::SILENCE) {
                    self.heard.store(true, Ordering::Relaxed);
                }
                send(out, &block[..count], &mut left)?;
                delivered = Instant::now();
                continue;
            }
            let quiet = delivered.elapsed();
            if quiet > STALL {
                let due = frames(self.rate, quiet).saturating_sub(padded);
                send_silence(out, due, &mut left)?;
                padded += due;
                self.padded.fetch_add(due as u64, Ordering::Relaxed);
            }
            thread::sleep(TICK);
        }
        Ok(())
    }
}

fn frames(rate: SampleRate, time: Duration) -> usize {
    let frames = time.as_micros() * u128::from(rate.hz()) / 1_000_000;
    usize::try_from(frames).unwrap_or(usize::MAX)
}

fn send_silence(out: &mut dyn Write, mut count: usize, left: &mut u64) -> io::Result<()> {
    while count > 0 && *left > 0 {
        let part = count
            .min(BLOCK)
            .min(usize::try_from(*left).unwrap_or(BLOCK));
        send(out, &[Frame::SILENCE; BLOCK][..part], left)?;
        count -= part;
    }
    Ok(())
}

/// Sends at most `BLOCK` frames.
fn send(out: &mut dyn Write, frames: &[Frame], left: &mut u64) -> io::Result<()> {
    let mut bytes = [0; BLOCK * Frame::S16LE_BYTES];
    let (chunks, _) = bytes.as_chunks_mut::<{ Frame::S16LE_BYTES }>();
    for (chunk, frame) in chunks.iter_mut().zip(frames) {
        *chunk = frame.to_s16le();
    }
    out.write_all(&bytes[..frames.len() * Frame::S16LE_BYTES])?;
    *left -= frames.len() as u64;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::frame_ring;
    use std::num::NonZeroUsize;
    use std::sync::Arc;

    const RATE: SampleRate = SampleRate::CD;
    const BUFFER: Duration = Duration::from_millis(100);

    /// Takes a number of bytes, waits once, and hangs up in the end.
    struct Receiver {
        got: Vec<u8>,
        pause_at: usize,
        pause: Duration,
        end: Instant,
    }

    impl Write for Receiver {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if Instant::now() > self.end {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            if self.got.len() >= self.pause_at {
                thread::sleep(std::mem::take(&mut self.pause));
            }
            self.got.extend(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn sound(number: usize) -> Frame {
        let value = (number % 30_000 + 1) as f32 / 32_768.0;
        Frame {
            left: value,
            right: value,
        }
    }

    /// Streams for `length` while a source delivers 10 ms at a time, except
    /// during `gap`. Returns the frame values after the first silence.
    fn run(length: u64, gap: std::ops::Range<u64>, pause: Duration) -> (Vec<usize>, LiveSource) {
        let capacity = LiveSource::ring_frames(RATE, BUFFER);
        let (mut writer, reader) = frame_ring(NonZeroUsize::new(capacity).unwrap());
        let source = Arc::new(LiveSource::new(reader, RATE, BUFFER));
        // Queued before the stream begins, so it must not be heard.
        assert_eq!(writer.write(&[sound(20_000); 100]), 100);
        let start = Instant::now();
        let length = Duration::from_millis(length);
        let feeder = thread::spawn(move || {
            let mut number = 0;
            thread::sleep(Duration::from_millis(30));
            while start.elapsed() < length {
                let due = frames(RATE, start.elapsed());
                let block: Vec<_> = (number..due).map(sound).collect();
                number = due;
                if !gap.contains(&(start.elapsed().as_millis() as u64)) {
                    let _ = writer.write(&block);
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        let mut receiver = Receiver {
            got: Vec::new(),
            pause_at: 80_000,
            pause,
            end: start + length,
        };
        assert!(source.write(&mut receiver).is_err());
        feeder.join().unwrap();
        let values: Vec<usize> = receiver.got[44..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|frame| usize::from(u16::from_le_bytes([frame[0], frame[1]])))
            .collect();
        let buffered = frames(RATE, BUFFER);
        assert!(values[..buffered].iter().all(|value| *value == 0));
        let next = values[buffered..].iter().find(|value| **value != 0);
        assert_ne!(next, Some(&20_001), "old audio was sent");
        let source = Arc::into_inner(source).unwrap();
        (values[buffered..].to_vec(), source)
    }

    /// Frames that do not follow the one before them.
    fn jumps(values: &[usize]) -> Vec<(usize, usize)> {
        values
            .windows(2)
            .filter(|pair| pair[1] != pair[0] % 30_000 + 1 && pair != &[0, 0])
            .map(|pair| (pair[0], pair[1]))
            .collect()
    }

    #[test]
    fn a_steady_source_passes_unchanged() {
        let (values, source) = run(700, 0..0, Duration::ZERO);
        assert_eq!(jumps(&values), []);
        assert!(source.take_heard() && !source.take_heard());
        assert_eq!((source.late(), source.padded()), Default::default());
    }

    #[test]
    fn a_quiet_source_becomes_silence_of_the_same_length() {
        let (values, source) = run(1500, 300..1000, Duration::ZERO);
        let zeros = values.iter().filter(|value| **value == 0).count();
        let expected = frames(RATE, Duration::from_millis(700));
        assert!(zeros.abs_diff(expected) < frames(RATE, STALL), "{zeros}");
        assert_eq!(jumps(&values).len(), 2, "{:?}", jumps(&values));
        assert!(source.padded() > Duration::from_millis(400));
    }

    #[test]
    fn a_slow_receiver_loses_audio_instead_of_falling_behind() {
        let (values, source) = run(2000, 0..0, Duration::from_millis(900));
        assert!(
            source.late() > Duration::from_millis(100),
            "{:?}",
            source.late()
        );
        // What came last is about as new as without the pause.
        let sent_late = frames(RATE, Duration::from_millis(2000)) % 30_000;
        let behind = (sent_late + 30_000 - values.last().unwrap()) % 30_000;
        assert!(behind < frames(RATE, BUFFER + SLACK), "{behind}");
    }

    #[test]
    fn a_new_request_takes_over() {
        let (_writer, reader) = frame_ring(NonZeroUsize::MIN);
        let source = LiveSource::new(reader, RATE, BUFFER);
        let receiver = |millis| Receiver {
            got: Vec::new(),
            pause_at: usize::MAX,
            pause: Duration::ZERO,
            end: Instant::now() + Duration::from_millis(millis),
        };
        thread::scope(|scope| {
            let first = scope.spawn(|| source.write(&mut receiver(10_000)));
            thread::sleep(Duration::from_millis(100));
            let second = source.write(&mut receiver(500));
            assert_eq!(second.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
            let first = first.join().unwrap();
            assert_eq!(first.unwrap_err().kind(), io::ErrorKind::ConnectionAborted);
        });
    }
}
