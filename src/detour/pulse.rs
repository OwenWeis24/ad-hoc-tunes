//! Makes an output called "ad-hoc-tunes" the default one, so that every program plays
//! into it. From there the sound goes on to a real output, or it is recorded.

use std::ffi::{CStr, CString};
use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use pulseaudio::protocol::{self, Command, LoadModuleParams, ProtocolError};
use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};

use super::Claim;
use crate::pulse::{Connection, Done, ModuleIndex, OWN_OUTPUT, is_own, service};

pub use crate::pulse::Error;

/// Nothing here has to be looked after.
pub const LOOK: Duration = Duration::MAX;
const PATIENCE: Duration = Duration::from_secs(3);
/// The file beside the service's socket that `Claim` locks.
const CLAIM: &str = "ad-hoc-tunes-output";
const MODULE: &CStr = c"module-null-sink";
/// It passes on what our output gets. This much later, in milliseconds.
const PASS_ON: &CStr = c"module-loopback";
const PASS_ON_LATENCY: u32 = 40;

pub fn claim_file() -> Result<PathBuf, Error> {
    Ok(service()?.with_file_name(CLAIM))
}

/// Ctrl-C and a closed terminal are not meant for the holder.
pub fn detach(holder: &mut std::process::Command) {
    holder.process_group(0);
}

/// Some terminals and desktops end every process they have started, and not only the
/// one in front. The holder must still clean up.
pub fn when_told_to_quit(quit: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let (mut told, waker) = UnixStream::pair()?;
    for signal in [SIGTERM, SIGHUP, SIGINT, SIGQUIT] {
        signal_hook::low_level::pipe::register(signal, waker.try_clone()?)?;
    }
    thread::spawn(move || {
        let _ = told.read(&mut [0]);
        quit();
    });
    Ok(())
}

/// The output to go back to.
fn before(claim: &mut Claim) -> Option<CString> {
    let name = CString::new(claim.noted().ok()?).ok()?;
    Some(name).filter(|name| !name.is_empty())
}

pub fn clear(claim: &mut Claim) -> Result<bool, Error> {
    clear_with(claim, &mut connect()?)
}

/// Removes our output, if there is one, after going back to the one before.
fn clear_with(claim: &mut Claim, connection: &mut Connection) -> Result<bool, Error> {
    let sinks: protocol::SinkInfoList = connection.ask(&Command::GetSinkInfoList)?;
    let modules: Vec<u32> = sinks
        .iter()
        .filter(|sink| is_own(&sink.name))
        .filter_map(|sink| sink.owner_module_index)
        .collect();
    // Whoever chose another output meanwhile keeps it.
    if default(connection)?.is_some_and(|name| is_own(&name))
        && let Some(before) = before(claim)
    {
        // It may have been unplugged. The service then finds another.
        let _: Result<Done, _> = connection.ask(&Command::SetDefaultSink(before));
    }
    // Without its source it could otherwise look for another, like a microphone.
    stop_passing(connection)?;
    for module in &modules {
        let Done = connection.ask(&Command::UnloadModule(*module))?;
    }
    claim.note(&[])?;
    Ok(!modules.is_empty())
}

pub struct Held(Claim);

impl Held {
    pub fn new(mut claim: Claim) -> Result<Self, Error> {
        let until = Instant::now() + PATIENCE;
        let mut connection = connect()?;
        clear_with(&mut claim, &mut connection)?;
        let own = CString::new(OWN_OUTPUT).unwrap_or_default();
        // The service needs a moment to choose another one after that.
        let mut before = default(&mut connection)?;
        while before.as_deref().is_some_and(is_own) && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
            before = default(&mut connection)?;
        }
        let noted = before.as_deref().filter(|name| !is_own(name));
        claim.note(noted.unwrap_or_default().to_bytes())?;
        // PipeWire would otherwise record it without the computer's volume.
        let arguments = format!(
            "sink_name={OWN_OUTPUT} channels=2 rate=48000 \
             sink_properties=\"device.description='ad-hoc-tunes' \
             monitor.channel-volumes=true\""
        );
        let ModuleIndex(_) = connection.ask(&Command::LoadModule(LoadModuleParams {
            name: MODULE.to_owned(),
            arguments: Some(CString::new(arguments).unwrap_or_default()),
        }))?;
        let mut held = Self(claim);
        // First, so that nothing is missed. A computer without any other output can
        // still play on a speaker.
        let _ = held.pass_to("");
        let switched = connection.ask(&Command::SetDefaultSink(own));
        if let Err(error) = switched.map(|Done| ()) {
            let _ = held.release();
            return Err(error.into());
        }
        Ok(held)
    }

    /// Without a name, or if there is no such output any more, it is the one from
    /// before, or else any.
    pub fn pass_to(&mut self, wanted: &str) -> Result<String, Error> {
        let mut connection = connect()?;
        let sinks: protocol::SinkInfoList = connection.ask(&Command::GetSinkInfoList)?;
        let before = before(&mut self.0);
        let find = |name: &[u8]| sinks.iter().find(|sink| sink.name.to_bytes() == name);
        let sink = find(wanted.as_bytes())
            .or_else(|| find(before?.to_bytes()))
            .or_else(|| sinks.iter().find(|sink| !is_own(&sink.name)))
            .filter(|sink| !is_own(&sink.name))
            .ok_or_else(|| ProtocolError::Invalid("this computer has no output".into()))?;
        let name = sink.name.to_string_lossy().into_owned();

        stop_passing(&mut connection)?;
        // Here the output that is heard has a volume. Two would add up, and the
        // service remembers the one that was set for a speaker.
        for own in sinks.iter().filter(|sink| is_own(&sink.name)) {
            let mut volume = protocol::ChannelVolume::empty();
            for _ in own.cvolume.channels() {
                volume.push(protocol::Volume::NORM);
            }
            let Done =
                connection.ask(&Command::SetSinkVolume(protocol::SetDeviceVolumeParams {
                    device_index: Some(own.index),
                    device_name: None,
                    volume,
                }))?;
        }
        let arguments = format!(
            "source={OWN_OUTPUT}.monitor sink=\"{name}\" latency_msec={PASS_ON_LATENCY} \
             source_dont_move=true sink_dont_move=true"
        );
        let ModuleIndex(_) = connection.ask(&Command::LoadModule(LoadModuleParams {
            name: PASS_ON.to_owned(),
            arguments: Some(CString::new(arguments).unwrap_or_default()),
        }))?;
        Ok(name)
    }

    pub fn keep(&mut self) -> Result<(), Error> {
        stop_passing(&mut connect()?)
    }

    pub fn look(&mut self) {}

    pub fn release(&mut self) -> Result<(), Error> {
        // The old connection may be long gone, with a service that restarted.
        clear(&mut self.0).map(|_| ())
    }
}

/// Ends the passing on, also that of a holder that was killed.
fn stop_passing(connection: &mut Connection) -> Result<(), Error> {
    let modules: protocol::ModuleInfoList = connection.ask(&Command::GetModuleInfoList)?;
    let source = format!("source={OWN_OUTPUT}.monitor");
    for module in &modules {
        let argument = module.argument.as_deref().unwrap_or_default();
        if module.name.as_c_str() == PASS_ON && argument.to_string_lossy().contains(&source) {
            let Done = connection.ask(&Command::UnloadModule(module.index))?;
        }
    }
    Ok(())
}

fn default(connection: &mut Connection) -> Result<Option<CString>, Error> {
    let server: protocol::ServerInfo = connection.ask(&Command::GetServerInfo)?;
    Ok(server.default_sink_name)
}

fn connect() -> Result<Connection, Error> {
    Connection::open(&service()?, &Arc::default())
}
