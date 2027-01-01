//! The connection to the sound service of macOS, CoreAudio, that `capture`, `output`
//! and `detour` share. It offers the same as `winaudio`.
//!
//! macOS calls into the program when it has or needs audio, on a thread that must
//! never wait. Here that thread only moves frames from or to a ring.

use std::cell::Cell;
use std::fmt;
use std::fs::{File, TryLockError};
use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use coreaudio::{
    AppTapAggregateDevice, AudioObject, AudioUnit, ComponentDescription, CoreAudioError,
    DEVICE_BUFFER_FRAME_SIZE, DEVICE_IS_ALIVE, DEVICE_NAME, DEVICE_NOMINAL_SAMPLE_RATE,
    DEVICE_OUTPUT_LATENCY, DEVICE_OUTPUT_MUTE, DEVICE_OUTPUT_VIRTUAL_MAIN_VOLUME,
    DEVICE_SAFETY_OFFSET_OUTPUT, DEVICE_UID, Device, ErrorKind, FormatFlags, FormatId, IOProc,
    MissingElement, MissingQualifier, OUTPUT_UNIT_CURRENT_DEVICE, Process, ProcessTap,
    SYSTEM_DEFAULT_OUTPUT, SYSTEM_TRANSLATE_PID_TO_PROCESS, SYSTEM_TRANSLATE_UID_TO_DEVICE,
    SampleEncoding, Scope, StreamDescription, System, TapDescription, TapMute,
    UNIT_INPUT_SET_RENDER_CALLBACK, UNIT_INPUT_STREAM_FORMAT, UnitRender, UnitRenderCallback,
};

use crate::audio::{Frame, FrameReader, FrameWriter, frame_ring};
use crate::domain::SampleRate;

/// How much recorded sound is kept until it is fetched.
const KEPT: Duration = Duration::from_millis(200);
/// How many frames are moved at once. They are on the stack of the audio thread.
const BLOCK: usize = 256;
/// How long a recording may take to run at the rate it was told to.
const PATIENCE: Duration = Duration::from_secs(1);

/// macOS has one sound service, which needs no address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Service;

pub fn service() -> Result<Service, Error> {
    Ok(Service)
}

#[derive(Debug)]
pub enum Error {
    /// This computer has no output that is plugged in, or not the wanted one.
    NoOutput,
    /// The output has no volume that programs can set, like many monitors.
    NoVolume,
    /// The user has not allowed the recording of system audio.
    NotAllowed,
    /// What was recorded or played on has changed, and has to be opened again.
    Changed,
    Service(CoreAudioError),
    Files(io::Error),
    /// The thread that played is gone.
    Ended,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoOutput => f.write_str("this computer has no such output, or none at all"),
            Self::NoVolume => f.write_str("this output has no volume that programs can set"),
            Self::NotAllowed => f.write_str(
                "allow this terminal app in System Settings > Privacy & Security > \
                 Screen & System Audio Recording, then reopen it",
            ),
            Self::Changed => f.write_str("the output is gone or has changed"),
            Self::Service(error) => write!(f, "the sound service failed: {error}"),
            Self::Files(error) => error.fmt(f),
            Self::Ended => f.write_str("playback ended unexpectedly"),
        }
    }
}

impl std::error::Error for Error {}

impl From<CoreAudioError> for Error {
    fn from(error: CoreAudioError) -> Self {
        match error.kind() {
            ErrorKind::BadDevice | ErrorKind::BadObject => Self::NoOutput,
            _ => Self::Service(error),
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Files(error)
    }
}

/// The folder for what only matters while programs run. Every user has their own.
pub fn folder() -> io::Result<PathBuf> {
    let folder = std::env::temp_dir().join("ad-hoc-tunes");
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// The file that names the process which passes sound on from one output to another.
const PASSER: &str = "passer";

/// Says that this process passes sound on, so that recordings leave out the copy.
/// The file counts only while it is locked, and macOS ends the lock with the process.
pub struct Passer(#[expect(dead_code, reason = "it is there to be locked")] File);

impl Passer {
    pub fn new() -> io::Result<Self> {
        let mut file = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(folder()?.join(PASSER))?;
        // Others hold it only for the moment in which they look.
        file.lock()?;
        file.set_len(0)?;
        file.write_all(std::process::id().to_string().as_bytes())?;
        Ok(Self(file))
    }

    /// The number of the process that passes sound on now.
    pub fn current() -> Option<u32> {
        let path = folder().ok()?.join(PASSER);
        let file = File::open(&path).ok()?;
        match file.try_lock_shared() {
            Err(TryLockError::WouldBlock) => std::fs::read_to_string(path).ok()?.parse().ok(),
            _ => None,
        }
    }
}

fn system() -> AudioObject<System> {
    AudioObject::default()
}

/// Nothing has this number.
const NOTHING: u32 = 0;

/// What CoreAudio calls a process. `None` if that has nothing to do with sound.
fn process(number: u32) -> Option<AudioObject<Process>> {
    let number = i32::try_from(number).ok()?;
    let found = system().get_property(SYSTEM_TRANSLATE_PID_TO_PROCESS.with_qualifier(number));
    found
        .ok()
        .filter(|id| *id != NOTHING)
        .map(AudioObject::from)
}

/// An output of this computer.
pub struct Endpoint(AudioObject<Device>);

impl Endpoint {
    fn new(id: u32) -> Result<Self, Error> {
        if id == NOTHING {
            return Err(Error::NoOutput);
        }
        Ok(Self(AudioObject::from(id)))
    }

    /// The default one.
    pub fn current() -> Result<Self, Error> {
        Self::new(system().get_property(SYSTEM_DEFAULT_OUTPUT)?)
    }

    /// By its identifier.
    pub fn find(id: &str) -> Result<Self, Error> {
        let wanted = SYSTEM_TRANSLATE_UID_TO_DEVICE.with_qualifier(id.to_owned());
        Self::new(system().get_property(wanted)?)
    }

    /// Every output that can play now.
    pub fn all() -> Result<Vec<Self>, Error> {
        let found = system().devices_with_scope(Scope::Output)?;
        Ok(found.into_iter().map(Self).collect())
    }

    pub fn id(&self) -> Result<String, Error> {
        Ok(self.0.get_property(DEVICE_UID)?)
    }

    /// The name that macOS shows.
    pub fn name(&self) -> Result<String, Error> {
        let name: String = self.0.get_property(DEVICE_NAME)?;
        Ok(name.replace(char::is_control, " "))
    }

    /// From 0 to 1, as on the slider of macOS.
    pub fn volume(&self) -> Result<f32, Error> {
        let volume = self.0.get_property(DEVICE_OUTPUT_VIRTUAL_MAIN_VOLUME);
        volume.map_err(no_volume)
    }

    /// Left and right keep their balance.
    pub fn set_volume(&self, volume: f32) -> Result<(), Error> {
        let set = self
            .0
            .set_property(DEVICE_OUTPUT_VIRTUAL_MAIN_VOLUME, volume);
        set.map_err(no_volume)
    }

    /// An output that cannot be muted is not.
    pub fn is_muted(&self) -> Result<bool, Error> {
        match self.0.get_property(DEVICE_OUTPUT_MUTE.for_element(0)) {
            Err(error) if matches!(error.kind(), ErrorKind::UnknownProperty) => Ok(false),
            muted => Ok(muted?),
        }
    }

    pub fn set_muted(&self, muted: bool) -> Result<(), Error> {
        let mute = DEVICE_OUTPUT_MUTE.for_element(0);
        Ok(self.0.set_property(mute, muted)?)
    }

    fn is_alive(&self) -> bool {
        self.0.get_property(DEVICE_IS_ALIVE).unwrap_or(false)
    }

    /// Seconds from the moment in which macOS asks for a frame until it is heard.
    fn latency(&self) -> f64 {
        let latency = self.0.get_property(DEVICE_OUTPUT_LATENCY).unwrap_or(0);
        let margin = self.0.get_property(DEVICE_SAFETY_OFFSET_OUTPUT);
        let buffer = self.0.get_property(DEVICE_BUFFER_FRAME_SIZE).unwrap_or(0);
        let rate = self.0.get_property(DEVICE_NOMINAL_SAMPLE_RATE);
        let rate = rate.ok().filter(|rate| *rate > 0.0).unwrap_or(48_000.0);
        f64::from(latency + margin.unwrap_or(0) + buffer) / rate
    }
}

fn no_volume(error: CoreAudioError) -> Error {
    match error.kind() {
        ErrorKind::UnknownProperty | ErrorKind::UnsupportedOperation => Error::NoVolume,
        _ => error.into(),
    }
}

/// What other programs hear of themselves while they are recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Others {
    Heard,
    /// Their sound goes only into the recording, on every output. This ends with the
    /// recording, and with this process, however that ends.
    Muted,
}

/// A recording of everything that this computer plays, on any output. It is the same
/// at every volume and when muted. While nothing plays, it may give nothing.
pub struct Loopback {
    // Dropped in this order.
    _calls: IOProc,
    device: AppTapAggregateDevice,
    _tap: ProcessTap,
    recorded: FrameReader,
    rate: f64,
}

impl Loopback {
    /// Leaves out what the process with the number `without` plays. The first time,
    /// macOS may ask the user for permission, and this waits for the answer.
    pub fn open(without: Option<u32>, rate: SampleRate) -> Result<Self, Error> {
        Self::listen(without, rate, Others::Heard)
    }

    pub fn listen(without: Option<u32>, rate: SampleRate, others: Others) -> Result<Self, Error> {
        // Without it, a recording is silent and a mute still works.
        if !is_allowed()? {
            return Err(Error::NotAllowed);
        }
        let without: Vec<_> = without.and_then(process).into_iter().collect();
        let mute = match others {
            Others::Heard => TapMute::Unmuted,
            Others::Muted => TapMute::Muted,
        };
        let mut description = TapDescription::stereo_global(&without);
        description.mute = mute;
        Self::tap(description, rate)
    }

    fn tap(mut description: TapDescription, rate: SampleRate) -> Result<Self, Error> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let name = "ad-hoc-tunes";
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let id = format!("{name}-{}-{number}", std::process::id());
        description.name = name.into();
        let tap = ProcessTap::new(&description)?;
        // macOS gives no access to a tap but through a device that contains it.
        let device = AppTapAggregateDevice::with_tap(name, &id, tap.uid())?;
        let rate_in_hz = f64::from(rate.hz());
        run_at(&device.device(), rate_in_hz)?;

        let room = KEPT.as_millis() as usize * rate.hz() as usize / 1000;
        let (mut writer, recorded) =
            frame_ring(NonZeroUsize::new(room).unwrap_or(NonZeroUsize::MIN));
        let mut calls = device.device().add_io_proc(Scope::Input, move |buffers| {
            // Left and right alternate in one buffer.
            if let Some(buffer) = buffers.first()
                && buffer.get_channels() == 2
            {
                store(buffer.data, &mut writer);
            }
        })?;
        calls.play()?;
        Ok(Self {
            _calls: calls,
            device,
            _tap: tap,
            recorded,
            rate: rate_in_hz,
        })
    }

    /// Appends what was recorded since the last call.
    pub fn read(&mut self, frames: &mut Vec<Frame>) -> Result<(), Error> {
        let start = frames.len();
        frames.resize(start + self.recorded.queued(), Frame::SILENCE);
        let count = self.recorded.read(&mut frames[start..]);
        frames.truncate(start + count);
        let rate = self
            .device
            .device()
            .get_property(DEVICE_NOMINAL_SAMPLE_RATE);
        if rate.ok() != Some(self.rate) {
            return Err(Error::Changed);
        }
        Ok(())
    }
}

/// macOS converts to the rate of the device that contains the recording. That is at
/// first the rate of the output, and a change of it takes a moment.
fn run_at(device: &AudioObject<Device>, rate: f64) -> Result<(), Error> {
    if device.get_property(DEVICE_NOMINAL_SAMPLE_RATE)? == rate {
        return Ok(());
    }
    device.set_property(DEVICE_NOMINAL_SAMPLE_RATE, rate)?;
    let until = Instant::now() + PATIENCE;
    while device.get_property(DEVICE_NOMINAL_SAMPLE_RATE)? != rate {
        if Instant::now() > until {
            return Err(Error::Changed);
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

/// On the audio thread. What does not fit is lost: nobody fetched it in time.
fn store(samples: &[f32], writer: &mut FrameWriter) {
    let mut block = [Frame::SILENCE; BLOCK];
    for part in samples.as_chunks::<2>().0.chunks(BLOCK) {
        for (frame, [left, right]) in block.iter_mut().zip(part) {
            (frame.left, frame.right) = (*left, *right);
        }
        let _ = writer.write(&block[..part.len()]);
    }
}

/// Whether the user lets this program record. macOS does not say: a recording is
/// just silent. So this records only itself, playing far too quietly to be heard.
/// The answer stays the same for as long as a program runs.
fn is_allowed() -> Result<bool, Error> {
    static ANSWER: OnceLock<bool> = OnceLock::new();
    const INAUDIBLE: f32 = 0.000_01;
    const ENOUGH: Duration = Duration::from_millis(300);

    if let Some(answer) = ANSWER.get() {
        return Ok(*answer);
    }
    let rate = SampleRate::CD;
    let enough = ENOUGH.as_millis() as usize * rate.hz() as usize / 1000;
    let mut playback = Playback::open(None, rate, 2 * PATIENCE)?;
    let signal = |number: usize| {
        let sample = if (number / 32).is_multiple_of(2) {
            INAUDIBLE
        } else {
            -INAUDIBLE
        };
        Frame {
            left: sample,
            right: sample,
        }
    };
    let signal: Vec<Frame> = (0..playback.room()?).map(signal).collect();
    playback.write(&signal)?;
    playback.start()?;
    let Some(own) = process(std::process::id()) else {
        return Ok(true);
    };
    let mut recording = Loopback::tap(TapDescription::stereo_mixdown(&[own]), rate)?;
    let until = Instant::now() + PATIENCE;
    let (mut frames, mut count) = (Vec::new(), 0);
    while Instant::now() < until && count < enough {
        recording.read(&mut frames)?;
        if frames.iter().any(|frame| *frame != Frame::SILENCE) {
            return Ok(*ANSWER.get_or_init(|| true));
        }
        count += frames.len();
        frames.clear();
        thread::sleep(Duration::from_millis(5));
    }
    // Without any frames, it is not known.
    Ok(count < enough || *ANSWER.get_or_init(|| false))
}

/// Audio on its way to an output.
pub struct Playback {
    unit: AudioUnit,
    /// The output it was told to play on, or else it follows the default one.
    output: Option<Endpoint>,
    writer: FrameWriter,
    room: u64,
    rate: f64,
    written: u64,
    /// How many frames macOS has taken, now and when that was last looked at.
    taken: Arc<AtomicU64>,
    last: u64,
    at: Cell<Instant>,
}

impl Playback {
    /// Without an output, macOS plays on the default one, and moves the sound along
    /// when the user makes another output the default.
    pub fn open(
        output: Option<&Endpoint>,
        rate: SampleRate,
        buffer: Duration,
    ) -> Result<Self, Error> {
        // There may be none.
        Endpoint::current()?;
        let kind = if output.is_some() { *b"ahal" } else { *b"def " };
        let unit = AudioUnit::new(ComponentDescription::new(*b"auou", kind, *b"appl"))?;
        let output = output.map(|output| Endpoint(output.0));
        if let Some(output) = &output {
            unit.set_property(OUTPUT_UNIT_CURRENT_DEVICE, output.0.id())?;
        }
        unit.set_property(UNIT_INPUT_STREAM_FORMAT.for_element(0), format(rate))?;

        let room = buffer.as_millis() as usize * rate.hz() as usize / 1000;
        let (writer, mut reader) = frame_ring(NonZeroUsize::new(room).unwrap_or(NonZeroUsize::MIN));
        let taken = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&taken);
        let fill = UnitRenderCallback::new(move |render| {
            let real = fetch(render, &mut reader);
            count.fetch_add(real, Ordering::Release);
        });
        unit.set_property(UNIT_INPUT_SET_RENDER_CALLBACK.for_element(0), fill)?;
        unit.initialize()?;
        Ok(Self {
            unit,
            output,
            writer,
            room: room as u64,
            rate: f64::from(rate.hz()),
            written: 0,
            taken,
            last: 0,
            at: Cell::new(Instant::now()),
        })
    }

    pub fn start(&self) -> Result<(), Error> {
        self.at.set(Instant::now());
        Ok(self.unit.start()?)
    }

    /// Holds the sound. `start` goes on with it.
    pub fn stop(&self) -> Result<(), Error> {
        Ok(self.unit.stop()?)
    }

    /// How many more frames fit. An error if the output is gone.
    pub fn room(&self) -> Result<usize, Error> {
        match &self.output {
            Some(output) if !output.is_alive() => return Err(Error::Changed),
            Some(_) => {}
            None => {
                Endpoint::current()?;
            }
        }
        Ok(self.room as usize - self.queued()?)
    }

    /// How many frames wait to be played.
    pub fn queued(&self) -> Result<usize, Error> {
        Ok((self.written - self.taken.load(Ordering::Acquire)) as usize)
    }

    /// Takes at most `room` frames.
    pub fn write(&mut self, frames: &[Frame]) -> Result<(), Error> {
        self.written += self.writer.write(frames) as u64;
        Ok(())
    }

    /// Seconds of audio that have been heard.
    pub fn played(&mut self) -> Result<f64, Error> {
        let taken = self.taken.load(Ordering::Acquire);
        if taken != self.last {
            self.last = taken;
            self.at.set(Instant::now());
        }
        let latency = match &self.output {
            Some(output) => output.latency(),
            None => Endpoint::current()?.latency(),
        };
        // What was taken last is heard after the latency.
        let left = (latency - self.at.get().elapsed().as_secs_f64()).max(0.0);
        Ok((taken as f64 / self.rate - left).max(0.0))
    }
}

/// Two channels of 32-bit samples, each in a buffer of its own. macOS converts.
fn format(rate: SampleRate) -> StreamDescription {
    let flags = FormatFlags::new(SampleEncoding::Float, false, true, false, false);
    StreamDescription::new(
        f64::from(rate.hz()),
        FormatId::LinearPCM,
        flags,
        4,
        1,
        4,
        2,
        32,
    )
}

/// On the audio thread. Returns how many frames were not just silence for want of more.
fn fetch(render: &mut UnitRender, reader: &mut FrameReader) -> u64 {
    let mut block = [Frame::SILENCE; BLOCK];
    let wanted = render.frames() as usize;
    let (mut done, mut real) = (0, 0);
    while done < wanted {
        let count = BLOCK.min(wanted - done);
        let frames = &mut block[..count];
        real += count - reader.read_or_silence(frames);
        for buffer in 0..render.buffer_count() {
            let samples = render.samples(buffer).iter_mut().skip(done);
            for (sample, frame) in samples.zip(&*frames) {
                *sample = if buffer == 0 { frame.left } else { frame.right };
            }
        }
        done += count;
    }
    real as u64
}
