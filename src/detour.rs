//! Switches the computer's output to one that nobody hears, so that its sound can
//! be recorded and played elsewhere instead.
//!
//! A process of its own holds that output. It puts everything back as soon as
//! this program is gone, for whatever reason: a closed terminal or a crash must
//! not leave the computer silent.

use std::ffi::{CStr, CString};
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use pulseaudio::protocol::{self, Command, LoadModuleParams, ProtocolError};

use crate::pulse::{Connection, Done, Error, ModuleIndex, OWN_OUTPUT, service};

/// The hidden command that runs `hold`.
pub const COMMAND: &str = "hold-output";
const PATIENCE: Duration = Duration::from_secs(3);
const READY: &str = "ready";
const MODULE: &CStr = c"module-null-sink";

#[derive(Debug)]
pub struct Failure(String);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot switch the computer's output: {}", self.0)
    }
}

impl std::error::Error for Failure {}

/// While this lives, programs play into an output without a sound of its own.
pub struct Detour {
    holder: Child,
    /// The holder ends when this is closed, also by the death of this process.
    line: Option<ChildStdin>,
}

impl Detour {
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
        let answer = holder.stdout.take();
        let this = Self { holder, line };
        let mut text = String::new();
        if let Some(answer) = answer {
            BufReader::new(answer)
                .read_line(&mut text)
                .map_err(failed)?;
        }
        match text.trim() {
            READY => Ok(this),
            "" => Err(Failure("the helper process ended".into())),
            reason => Err(Failure(reason.to_owned())),
        }
    }
}

impl Drop for Detour {
    fn drop(&mut self) {
        self.line = None;
        // It gives up on its own if the service does not answer.
        let _ = self.holder.wait();
    }
}

/// The holder: switches, says so on `out`, and switches back when `line` ends.
pub fn hold(line: &mut dyn Read, out: &mut dyn Write) -> io::Result<()> {
    let held = match Held::new() {
        Ok(held) => held,
        Err(error) => return writeln!(out, "{error}"),
    };
    // Even if nobody listens any more, the end has to be waited for and undone.
    let _ = writeln!(out, "{READY}").and_then(|()| out.flush());
    let _ = io::copy(line, &mut io::sink());
    held.release().map_err(io::Error::other)
}

struct Held {
    name: CString,
    module: u32,
    before: Option<CString>,
}

impl Held {
    fn new() -> Result<Self, Error> {
        let mut connection = connect()?;
        // The holder of a program that was killed just now may still be busy.
        let until = Instant::now() + PATIENCE;
        while exists(&mut connection)? {
            if Instant::now() > until {
                let text = "another ad-hoc-tunes sends the computer's sound to a speaker";
                return Err(ProtocolError::Invalid(text.into()).into());
            }
            thread::sleep(Duration::from_millis(50));
        }
        let server: protocol::ServerInfo = connection.ask(&Command::GetServerInfo)?;
        // PipeWire would otherwise record it without the computer's volume.
        let arguments = format!(
            "sink_name={OWN_OUTPUT} channels=2 rate=48000 \
             sink_properties=\"device.description='Sonos (ad-hoc-tunes)' \
             monitor.channel-volumes=true\""
        );
        let text = |text: String| CString::new(text).unwrap_or_default();
        let ModuleIndex(module) = connection.ask(&Command::LoadModule(LoadModuleParams {
            name: MODULE.to_owned(),
            arguments: Some(text(arguments)),
        }))?;
        let held = Self {
            name: text(OWN_OUTPUT.into()),
            module,
            before: server.default_sink_name,
        };
        let switched = connection.ask(&Command::SetDefaultSink(held.name.clone()));
        if let Err(error) = switched.map(|Done| ()) {
            let _ = held.release();
            return Err(error.into());
        }
        Ok(held)
    }

    fn release(&self) -> Result<(), Error> {
        // The old connection may be long gone, with a service that restarted.
        let mut connection = connect()?;
        let server: protocol::ServerInfo = connection.ask(&Command::GetServerInfo)?;
        // Whoever chose another output meanwhile keeps it.
        if server.default_sink_name.as_ref() == Some(&self.name)
            && let Some(before) = &self.before
        {
            // It may have been unplugged. The service then finds another.
            let _: Result<Done, _> = connection.ask(&Command::SetDefaultSink(before.clone()));
        }
        // After a restart the number could be that of another module.
        if exists(&mut connection)? {
            let Done = connection.ask(&Command::UnloadModule(self.module))?;
        }
        Ok(())
    }
}

/// Whether there is an output with our name.
fn exists(connection: &mut Connection) -> Result<bool, Error> {
    let sinks: protocol::SinkInfoList = connection.ask(&Command::GetSinkInfoList)?;
    Ok(sinks
        .iter()
        .any(|sink| sink.name.to_bytes() == OWN_OUTPUT.as_bytes()))
}

fn connect() -> Result<Connection, Error> {
    Connection::open(&service()?, &Arc::default())
}
