//! The connection to the sound service of Windows, WASAPI, that `capture`, `output`
//! and `detour` share.
//!
//! The crate `wasapi` wraps nearly all of it safely. It leaves out the volume of an
//! output, so the few calls for that are here, in the only unsafe code of this
//! program.

use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use wasapi::{
    AudioCaptureClient, AudioClient, AudioClock, AudioRenderClient, Device, DeviceEnumerator,
    Direction, SampleType, StreamMode, WasapiError, WaveFormat,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::IMMDevice;
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::core::{HRESULT, Interface};

use crate::audio::Frame;
use crate::domain::SampleRate;

/// Audio travels as two 32-bit floating point samples per frame.
const FRAME_BYTES: usize = 8;
/// How much recorded sound Windows keeps until it is fetched.
const KEPT: Duration = Duration::from_millis(200);

/// `ERROR_NOT_FOUND`: there is no default output.
const NOT_FOUND: HRESULT = HRESULT(0x8007_0490_u32.cast_signed());

/// Windows has one sound service, which needs no address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Service;

pub fn service() -> Result<Service, Error> {
    Ok(Service)
}

#[derive(Debug)]
pub enum Error {
    /// This computer has no output that is switched on and plugged in.
    NoOutput,
    Service(WasapiError),
    Files(io::Error),
    /// The thread that played is gone.
    Ended,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoOutput => f.write_str(
                "this computer has no output. Plug one in, or enable one in the sound settings",
            ),
            Self::Service(error) => write!(f, "the sound service failed: {error}"),
            Self::Files(error) => error.fmt(f),
            Self::Ended => f.write_str("playback ended unexpectedly"),
        }
    }
}

impl std::error::Error for Error {}

impl From<WasapiError> for Error {
    fn from(error: WasapiError) -> Self {
        match error {
            WasapiError::Windows(error) if error.code() == NOT_FOUND => Self::NoOutput,
            error => Self::Service(error),
        }
    }
}

impl From<windows::core::Error> for Error {
    fn from(error: windows::core::Error) -> Self {
        WasapiError::Windows(error).into()
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Files(error)
    }
}

/// The folder for what only matters while programs run.
pub fn folder() -> io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let base = base.filter(|path| path.is_absolute());
    let folder = base
        .ok_or_else(|| io::Error::other("LOCALAPPDATA is not set"))?
        .join("ad-hoc-tunes");
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// The file that names the process which passes sound on from one output to another.
const PASSER: &str = "passer";
/// From `windows::Win32::Storage::FileSystem`.
const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;

/// Says that this process passes sound on, so that recordings leave out the copy.
/// Windows removes the file with the process, however that ends.
pub struct Passer(#[expect(dead_code, reason = "it is there to be open")] File);

impl Passer {
    pub fn new() -> io::Result<Self> {
        let mut file = File::options()
            .write(true)
            .create(true)
            .truncate(true)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(folder()?.join(PASSER))?;
        file.write_all(std::process::id().to_string().as_bytes())?;
        Ok(Self(file))
    }

    /// The number of the process that passes sound on now.
    pub fn current() -> Option<u32> {
        let text = std::fs::read_to_string(folder().ok()?.join(PASSER)).ok()?;
        text.parse().ok()
    }
}

/// An output of this computer. It stays with the thread that looked it up.
pub struct Endpoint(Device);

fn devices() -> Result<DeviceEnumerator, Error> {
    // Once, for every thread and until the program ends.
    static READY: OnceLock<windows::core::Result<()>> = OnceLock::new();
    READY.get_or_init(windows::core::init_mta).clone()?;
    Ok(DeviceEnumerator::new()?)
}

impl Endpoint {
    /// The default one.
    pub fn current() -> Result<Self, Error> {
        Ok(Self(devices()?.get_default_device(Direction::Render)?))
    }

    /// By its identifier. It may be unplugged.
    pub fn find(id: &str) -> Result<Self, Error> {
        Ok(Self(devices()?.get_device(id)?))
    }

    /// Every output that can play now.
    pub fn all() -> Result<Vec<Self>, Error> {
        let found = devices()?.get_device_collection(Direction::Render)?;
        let mut all = Vec::new();
        for index in 0..found.get_nbr_devices()? {
            all.push(Self(found.get_device_at_index(index)?));
        }
        Ok(all)
    }

    pub fn id(&self) -> Result<String, Error> {
        Ok(self.0.get_id()?)
    }

    /// The name that Windows shows.
    pub fn name(&self) -> Result<String, Error> {
        Ok(self.0.get_friendlyname()?.replace(char::is_control, " "))
    }

    #[expect(unsafe_code, reason = "no safe crate has this call")]
    fn volume_control(&self) -> Result<IAudioEndpointVolume, Error> {
        let raw = self.0.as_raw();
        // SAFETY: `raw` is the live `IMMDevice` of `self.0`, which outlives the
        // borrow, and is used on the thread that made it, as `Device` is not `Send`.
        let control = unsafe {
            let device = IMMDevice::from_raw_borrowed(&raw).ok_or(Error::NoOutput)?;
            device.Activate(CLSCTX_ALL, None)?
        };
        Ok(control)
    }

    /// From 0 to 1, as on the slider of Windows.
    #[expect(unsafe_code, reason = "no safe crate has this call")]
    pub fn volume(&self) -> Result<f32, Error> {
        let control = self.volume_control()?;
        // SAFETY: a live interface, and a call without arguments.
        Ok(unsafe { control.GetMasterVolumeLevelScalar() }?)
    }

    /// Left and right keep their balance.
    #[expect(unsafe_code, reason = "no safe crate has this call")]
    pub fn set_volume(&self, volume: f32) -> Result<(), Error> {
        let control = self.volume_control()?;
        // SAFETY: a live interface. The second argument may be null.
        Ok(unsafe { control.SetMasterVolumeLevelScalar(volume, std::ptr::null()) }?)
    }

    #[expect(unsafe_code, reason = "no safe crate has this call")]
    pub fn is_muted(&self) -> Result<bool, Error> {
        let control = self.volume_control()?;
        // SAFETY: a live interface, and a call without arguments.
        Ok(unsafe { control.GetMute() }?.as_bool())
    }

    #[expect(unsafe_code, reason = "no safe crate has this call")]
    pub fn set_muted(&self, muted: bool) -> Result<(), Error> {
        let control = self.volume_control()?;
        // SAFETY: a live interface. The second argument may be null.
        Ok(unsafe { control.SetMute(muted, std::ptr::null()) }?)
    }
}

fn format(rate: SampleRate) -> WaveFormat {
    WaveFormat::new(32, 32, SampleType::Float, rate.hz() as usize, 2, None)
}

/// Windows converts to the format above, and is asked for news instead of giving it.
fn mode(buffer: Duration) -> StreamMode {
    StreamMode::PollingShared {
        autoconvert: true,
        buffer_duration_hns: i64::try_from(buffer.as_nanos() / 100).unwrap_or(i64::MAX),
    }
}

/// No process has this number: they are all far lower.
const NOBODY: u32 = 0xFFFF_FFF0;

/// A recording of everything that this computer plays, on any output. Unlike a
/// recording of one output, it is the same at every volume and when muted: many
/// outputs, above all monitors, are recorded as quiet as they are set.
pub struct Loopback {
    client: AudioClient,
    packets: AudioCaptureClient,
    bytes: Vec<u8>,
}

impl Loopback {
    /// Leaves out what the process with the number `without` plays.
    pub fn open(without: Option<u32>, rate: SampleRate) -> Result<Self, Error> {
        devices()?;
        let without = without.unwrap_or(NOBODY);
        let mut client = AudioClient::new_application_loopback_client(without, false).join()?;
        client.initialize_client(&format(rate), Direction::Capture, mode(KEPT), None)?;
        let packets = client.get_audiocaptureclient()?;
        client.start_stream()?;
        Ok(Self {
            client,
            packets,
            bytes: Vec::new(),
        })
    }

    /// Appends what was recorded since the last call.
    pub fn read(&mut self, frames: &mut Vec<Frame>) -> Result<(), Error> {
        while let Some(waiting @ 1..) = self.packets.get_next_packet_size()? {
            let bytes = waiting as usize * FRAME_BYTES;
            if self.bytes.len() < bytes {
                self.bytes.resize(bytes, 0);
            }
            let (count, _) = self.packets.read_from_device(&mut self.bytes)?;
            let (samples, _) = self.bytes[..count as usize * FRAME_BYTES].as_chunks();
            frames.extend(samples.iter().map(frame));
        }
        Ok(())
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        let _ = self.client.stop_stream();
    }
}

fn frame(bytes: &[u8; FRAME_BYTES]) -> Frame {
    let [a, b, c, d, e, f, g, h] = *bytes;
    Frame {
        left: f32::from_le_bytes([a, b, c, d]),
        right: f32::from_le_bytes([e, f, g, h]),
    }
}

/// Audio on its way to an output.
pub struct Playback {
    client: AudioClient,
    render: AudioRenderClient,
    clock: AudioClock,
    /// Steps of the clock per second.
    steps: f64,
    /// Seconds played up to now, and the part that the clock no longer counts.
    last: f64,
    before: f64,
    bytes: Vec<u8>,
}

impl Playback {
    /// Without an output, Windows plays on the default one, and moves the sound along
    /// when the user makes another output the default.
    pub fn open(
        output: Option<&Endpoint>,
        rate: SampleRate,
        buffer: Duration,
    ) -> Result<Self, Error> {
        let mut client = match output {
            Some(output) => output.0.get_iaudioclient()?,
            None => {
                devices()?;
                AudioClient::new_default_device_client(Direction::Render).join()?
            }
        };
        client.initialize_client(&format(rate), Direction::Render, mode(buffer), None)?;
        let clock = client.get_audioclock()?;
        Ok(Self {
            render: client.get_audiorenderclient()?,
            steps: clock.get_frequency()? as f64,
            clock,
            client,
            last: 0.0,
            before: 0.0,
            bytes: Vec::new(),
        })
    }

    pub fn start(&self) -> Result<(), Error> {
        Ok(self.client.start_stream()?)
    }

    /// Holds the sound. `start` goes on with it.
    pub fn stop(&self) -> Result<(), Error> {
        Ok(self.client.stop_stream()?)
    }

    /// How many more frames fit.
    pub fn room(&self) -> Result<usize, Error> {
        Ok(self.client.get_available_space_in_frames()? as usize)
    }

    /// How many frames wait to be played.
    pub fn queued(&self) -> Result<usize, Error> {
        Ok(self.client.get_current_padding()? as usize)
    }

    /// Takes at most `room` frames.
    pub fn write(&mut self, frames: &[Frame]) -> Result<(), Error> {
        self.bytes.clear();
        for frame in frames {
            self.bytes.extend(frame.left.to_le_bytes());
            self.bytes.extend(frame.right.to_le_bytes());
        }
        Ok(self.render.write_to_device(&self.bytes, None)?)
    }

    /// Seconds of audio that have been heard.
    pub fn played(&mut self) -> Result<f64, Error> {
        let (position, _) = self.clock.get_position()?;
        let now = position as f64 / self.steps;
        // In case the clock starts again on another output.
        if self.before + now < self.last {
            self.before = self.last;
        }
        self.last = self.before + now;
        Ok(self.last)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.client.stop_stream();
    }
}
