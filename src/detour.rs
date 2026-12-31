//! The output called "ad-hoc-tunes" that every program plays into while the
//! interface is open. From there the sound goes on to an output of this computer,
//! or it is recorded and sent to a speaker.
//!
//! A process of its own holds that output. It puts everything back as soon as
//! this program is gone, for whatever reason: a closed terminal or a crash must
//! not leave the computer silent. If that process is killed as well, the next
//! start puts things right.

use std::ffi::{CStr, CString};
use std::fmt;
use std::fs::{File, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant};

use pulseaudio::protocol::{self, Command, LoadModuleParams, ProtocolError};
use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};

use crate::pulse::{Connection, Done, Error, ModuleIndex, OWN_OUTPUT, is_own, service};

/// The hidden command that runs `hold`.
pub const COMMAND: &str = "hold-output";
const PATIENCE: Duration = Duration::from_secs(3);
/// How long the holder of a program that ended just now may still be busy. Short,
/// because the interface waits for this when it is opened a second time.
const HANDOVER: Duration = Duration::from_millis(500);
/// How often to try to switch back, and how long to wait in between.
const ATTEMPTS: u32 = 3;
const PAUSE: Duration = Duration::from_millis(300);
/// The file beside the service's socket that `Claim` locks.
const CLAIM: &str = "ad-hoc-tunes-output";
const READY: &str = "ready";
const MODULE: &CStr = c"module-null-sink";
/// It passes on what our output gets. This much later, in milliseconds.
const PASS_ON: &CStr = c"module-loopback";
const PASS_ON_LATENCY: u32 = 40;
/// What the holder is asked for, one per line.
const TO: &str = "to ";
const AWAY: &str = "away";

#[derive(Debug)]
pub struct Failure(String);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot switch the computer's output: {}", self.0)
    }
}

impl std::error::Error for Failure {}

/// While this lives, programs play into our output.
pub struct Detour {
    holder: Child,
    /// The holder ends when this is closed, also by the death of this process.
    line: Option<ChildStdin>,
    answers: Option<BufReader<ChildStdout>>,
}

impl Detour {
    /// The sound goes to the output that was the default one until told otherwise.
    /// `program` is this program's own file.
    pub fn start(program: &Path) -> Result<Self, Failure> {
        let failed = |error: io::Error| Failure(error.to_string());
        let mut holder = std::process::Command::new(program)
            .arg(COMMAND)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            // Ctrl-C and a closed terminal are not meant for it.
            .process_group(0)
            .spawn()
            .map_err(failed)?;
        let line = holder.stdin.take();
        let answers = holder.stdout.take().map(BufReader::new);
        let mut this = Self {
            holder,
            line,
            answers,
        };
        this.answer()?;
        Ok(this)
    }

    /// Passes the sound on to the named output, or without a name to the one that
    /// was the default before. Returns the name of the output it is.
    pub fn pass_to(&mut self, sink: Option<&str>) -> Result<String, Failure> {
        self.ask(&format!("{TO}{}", sink.unwrap_or_default()))
    }

    /// Keeps the sound from every output of this computer. It can be recorded.
    pub fn keep(&mut self) -> Result<(), Failure> {
        self.ask(AWAY).map(|_| ())
    }

    fn ask(&mut self, wish: &str) -> Result<String, Failure> {
        if let Some(line) = &mut self.line {
            writeln!(line, "{wish}").map_err(|error| Failure(error.to_string()))?;
        }
        self.answer()
    }

    fn answer(&mut self) -> Result<String, Failure> {
        let mut text = String::new();
        if let Some(answers) = &mut self.answers {
            answers
                .read_line(&mut text)
                .map_err(|error| Failure(error.to_string()))?;
        }
        let text = text.trim_end();
        match text.strip_prefix(READY) {
            Some(name) => Ok(name.trim_start().to_owned()),
            None if text.is_empty() => Err(Failure("the helper process ended".into())),
            None => Err(Failure(text.to_owned())),
        }
    }
}

impl Drop for Detour {
    fn drop(&mut self) {
        self.line = None;
        // It gives up on its own if the service does not answer.
        let done = self.holder.wait().is_ok_and(|status| status.success());
        if !done {
            // Somebody ended it, or the service was busy.
            let _ = recover();
        }
    }
}

/// The holder: switches, says so on `out`, does what `line` asks for, and switches
/// back when that ends or when it is told to quit itself.
pub fn hold(line: impl Read + Send + 'static, out: &mut dyn Write) -> io::Result<()> {
    // Some terminals and desktops end every process they have started, and not
    // only the one in front. This one must still clean up.
    let (mut quit, waker) = UnixStream::pair()?;
    for signal in [SIGTERM, SIGHUP, SIGINT, SIGQUIT] {
        signal_hook::low_level::pipe::register(signal, waker.try_clone()?)?;
    }
    let claim = match Claim::wait() {
        Ok(Some(claim)) => claim,
        Ok(None) => return writeln!(out, "another ad-hoc-tunes is open"),
        Err(error) => return writeln!(out, "{error}"),
    };
    let mut held = match Held::new(claim) {
        Ok(held) => held,
        Err(error) => return writeln!(out, "{error}"),
    };
    // Even if nobody listens any more, the end has to be waited for and undone.
    let _ = writeln!(out, "{READY}").and_then(|()| out.flush());
    let (sender, wishes) = channel();
    let quitting = sender.clone();
    thread::spawn(move || {
        let _ = quit.read(&mut [0]);
        let _ = quitting.send(None);
    });
    thread::spawn(move || {
        for wish in BufReader::new(line).lines().map_while(Result::ok) {
            let _ = sender.send(Some(wish));
        }
        let _ = sender.send(None);
    });
    while let Ok(Some(wish)) = wishes.recv() {
        let done = match wish.strip_prefix(TO) {
            Some(sink) => held.pass_to(sink),
            None => held.keep().map(|()| String::new()),
        };
        let _ = match done {
            Ok(sink) => writeln!(out, "{READY} {sink}"),
            Err(error) => writeln!(out, "{error}"),
        }
        .and_then(|()| out.flush());
    }
    let mut result = held.release();
    for _ in 1..ATTEMPTS {
        if result.is_ok() {
            break;
        }
        thread::sleep(PAUSE);
        result = held.release();
    }
    result.map_err(io::Error::other)
}

/// Gives the computer its output back if a holder was killed before it could.
/// Does nothing while one is at work. Returns whether there was something to do.
pub fn recover() -> Result<bool, Error> {
    match Claim::take()? {
        Some(mut claim) => claim.clear(&mut connect()?),
        None => Ok(false),
    }
}

/// The right to use our output. The system takes it back from a process that
/// dies, so an output that nobody has a claim to was left behind.
struct Claim(File);

impl Claim {
    fn take() -> Result<Option<Self>, Error> {
        let path = service()?.with_file_name(CLAIM);
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    /// `None` if another holder is at work and does not end soon.
    fn wait() -> Result<Option<Self>, Error> {
        let until = Instant::now() + HANDOVER;
        loop {
            let claim = Self::take()?;
            if claim.is_some() || Instant::now() > until {
                return Ok(claim);
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// The output to go back to, as noted by whoever had the claim last.
    fn before(&mut self) -> Option<CString> {
        let mut name = Vec::new();
        self.0.rewind().ok()?;
        self.0.read_to_end(&mut name).ok()?;
        CString::new(name).ok().filter(|name| !name.is_empty())
    }

    fn note(&mut self, before: Option<&CStr>) -> io::Result<()> {
        self.0.set_len(0)?;
        self.0.rewind()?;
        self.0.write_all(before.unwrap_or_default().to_bytes())
    }

    /// Removes our output, if there is one, after going back to the one before.
    fn clear(&mut self, connection: &mut Connection) -> Result<bool, Error> {
        let sinks: protocol::SinkInfoList = connection.ask(&Command::GetSinkInfoList)?;
        let modules: Vec<u32> = sinks
            .iter()
            .filter(|sink| is_own(&sink.name))
            .filter_map(|sink| sink.owner_module_index)
            .collect();
        // Whoever chose another output meanwhile keeps it.
        if default(connection)?.is_some_and(|name| is_own(&name))
            && let Some(before) = self.before()
        {
            // It may have been unplugged. The service then finds another.
            let _: Result<Done, _> = connection.ask(&Command::SetDefaultSink(before));
        }
        // Without its source it could otherwise look for another, like a microphone.
        stop_passing(connection)?;
        for module in &modules {
            let Done = connection.ask(&Command::UnloadModule(*module))?;
        }
        self.note(None)?;
        Ok(!modules.is_empty())
    }
}

struct Held(Claim);

impl Held {
    fn new(mut claim: Claim) -> Result<Self, Error> {
        let until = Instant::now() + PATIENCE;
        let mut connection = connect()?;
        claim.clear(&mut connection)?;
        let own = CString::new(OWN_OUTPUT).unwrap_or_default();
        // The service needs a moment to choose another one after that.
        let mut before = default(&mut connection)?;
        while before.as_deref().is_some_and(is_own) && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
            before = default(&mut connection)?;
        }
        claim.note(before.as_deref().filter(|name| !is_own(name)))?;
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
    fn pass_to(&mut self, wanted: &str) -> Result<String, Error> {
        let mut connection = connect()?;
        let sinks: protocol::SinkInfoList = connection.ask(&Command::GetSinkInfoList)?;
        let before = self.0.before();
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

    fn keep(&mut self) -> Result<(), Error> {
        stop_passing(&mut connect()?)
    }

    fn release(&mut self) -> Result<(), Error> {
        // The old connection may be long gone, with a service that restarted.
        self.0.clear(&mut connect()?).map(|_| ())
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
