use std::error::Error;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, IsTerminal, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ad_hoc_tunes::capture;
use ad_hoc_tunes::cast::{Failure, Timing};
use ad_hoc_tunes::config::{self, SpeakerDelay, Telling};
use ad_hoc_tunes::detour;
use ad_hoc_tunes::discovery::Search;
use ad_hoc_tunes::domain::SampleRate;
use ad_hoc_tunes::media::collect;
use ad_hoc_tunes::output::{self, FULL_VOLUME};
use ad_hoc_tunes::player::{Input, Notice, Plan, Player, shuffled};
use ad_hoc_tunes::sonos::{CONTROL_PORT, Household, Report, Speaker, find, household};
use ad_hoc_tunes::stream::Delivery;
use ad_hoc_tunes::system_stream::{self, Target, stream_system};
use ad_hoc_tunes::test_tone::write_test_tone;
use ad_hoc_tunes::tone_stream::stream_tone;
use ad_hoc_tunes::tui::{self, Choice, Setup, Wall};
use ad_hoc_tunes::visual::{Knob, Palette, SCENES, Settings, Show, Transition};
use ad_hoc_tunes::wallpaper;

const USAGE: &str = "\
usage:
  ad-hoc-tunes [file-or-folder]...
  ad-hoc-tunes tui [options] [file-or-folder]...
      Opens the full-screen interface. The main page chooses where this computer
      plays, also on a Sonos speaker, and how loud. A file or folder opens your
      music at once; without one, press f for ~/Music. Press ? for the keys.
  ad-hoc-tunes visualize [scene] [options]
      Opens the full-screen visualizer on the system audio: whatever this
      computer plays, from any program. No music files are needed.
      `visualize --list` names the scenes, palettes and transitions.
        --mix                  change the scene by itself
        --every <seconds>      ... after this time (5 to 600, or off)
        --gap <seconds>        ... in a silence this long (0.1 to 5, or off)
        --transition <name>    how one scene turns into the next
        --reactivity <0-200>   how strongly all scenes react, in percent
        --notes, --bass, --beat, --speed-up <0-200>   the same for one part of it
        --speed <10-400>      how fast all scenes move, whatever plays
        --style <name>         ascii, dots or blocks
        --zoom <direction>     in, out or off
        --render <mode>        balanced, quality, performance or lightweight
        --delay <seconds>      show the sound later than measured (-2 to 5)
        --palette <name>
        --background <kind>    auto, dark or light, as your terminal is
      These count for this time only. What you change in the settings (s) is kept.
  ad-hoc-tunes wallpaper [look] [--<setting> <value>]...
      Opens the full-screen wallpaper: an endless flight through neon particles
      that move with whatever this computer plays. `wallpaper --list` names the
      looks and settings.
  ad-hoc-tunes play [options] <file-or-folder>...
      Plays music files on this computer: MP3, FLAC, WAV, Ogg Vorbis, Opus and
      M4A (AAC-LC or ALAC). A folder stands for all the music inside it. While
      it plays, type a command and press Enter; `?` lists the commands.
  ad-hoc-tunes outputs
      Lists this computer's outputs.
  ad-hoc-tunes speakers [ip]
      Lists Sonos speakers with their IP addresses. If the search finds none,
      give the IP of any one speaker: it knows all the others.
  ad-hoc-tunes stream-system <name-or-ip> [--port <port>] [--buffer <ms>]
      Plays everything this computer plays on one speaker, until you quit. The
      speaker runs behind the computer by at least the buffer (0 to 5000
      milliseconds, default 500). Raise it if the sound breaks up.
  ad-hoc-tunes stream-tone <name-or-ip> [seconds] [--port <port>]
      Plays a 440 Hz test tone on one speaker (3 to 600 seconds, default 10).
      This replaces what the speaker is playing and does not change its volume.
      The speaker fetches the audio from this machine on TCP port 5901.
  ad-hoc-tunes test-tone <new-file.wav> [seconds]
      Writes the same tone to a file (default 1 second).
  ad-hoc-tunes --help | --version

options for `tui` and `play`:
  --on <where>     an output from `outputs`, or the name or IP of a speaker
  --shuffle        random order
  --repeat         start over after the last track
  --volume <0-100> on this computer only (default 100)
  --port <port>    where a speaker fetches the audio (default 5901)
  --               everything after this is a file, even if it starts with `-`

Spotify is not built yet.";

const CONTROLS: &str = "  p        pause or resume
  n        next track
  b        back to the start of the track, or to the previous one
  +30 -10  forward or back by seconds
  1:30     go to that time
  v 50     set the volume in percent, on this computer only
  Enter    show the position
  q        stop and quit";

const LIVE_CONTROLS: &str = "  p      pause or resume
  Enter  show the state
  q      stop and quit";
/// The usual rate of PipeWire, Windows and macOS, and one that Sonos accepts.
const LIVE_RATE: u32 = 48_000;
/// The delay is shown in tenths of a second.
const WORTH_SAYING: Duration = Duration::from_millis(100);

const TONE_HZ: f64 = 440.0;
/// One number for both directions a firewall must allow: search replies (UDP)
/// and the audio stream (TCP).
const PORT: u16 = 5901;

const NOTHING_FOUND: &str = "\
no Sonos speakers found. If you know one speaker's IP, try `ad-hoc-tunes speakers <ip>`:
it needs no search and lists every speaker. See \"Troubleshooting\" in README.md.";

const NO_COORDINATOR: &str = "the speaker's group has no reachable coordinator";

type Outcome = Result<(), Box<dyn Error>>;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let words: Option<Vec<&str>> = args.iter().map(|arg| arg.to_str()).collect();
    let result = match (args.as_slice(), words.as_deref()) {
        // Without a terminal, as in a script, the interface cannot be meant.
        ([], _) if !io::stdout().is_terminal() => return usage_error(),
        ([], _) => open_interface(Options::default()),
        ([command, rest @ ..], _) if command == "tui" => match parse_music(rest) {
            Some(options) => open_interface(options),
            None => return usage_error(),
        },
        (_, Some(["visualize" | "visualise", "--list"])) => {
            list_scenes();
            return ExitCode::SUCCESS;
        }
        (_, Some(["visualize" | "visualise", options @ ..])) => {
            let mut loaded = load_settings();
            match parse_look(options, &mut loaded.0) {
                Ok(scene) => open_full_screen(Some(scene), loaded, load_wallpaper().0),
                Err(error) => {
                    eprintln!("ad-hoc-tunes: {error}");
                    return ExitCode::from(2);
                }
            }
        }
        (_, Some(["wallpaper", "--list"])) => {
            list_wallpaper();
            return ExitCode::SUCCESS;
        }
        (_, Some(["wallpaper", options @ ..])) => {
            let (mut wall, notice) = load_wallpaper();
            match parse_wallpaper(options, &mut wall.settings) {
                Ok(()) => {
                    wall.open = true;
                    let mut loaded = load_settings();
                    loaded.2 = notice.or(loaded.2);
                    open_full_screen(None, loaded, wall)
                }
                Err(error) => {
                    eprintln!("ad-hoc-tunes: {error}");
                    return ExitCode::from(2);
                }
            }
        }
        // Only for this program itself; see `detour`.
        (_, Some([detour::COMMAND])) => {
            detour::hold(io::stdin(), &mut io::stdout()).map_err(Into::into)
        }
        (_, Some(["outputs"])) => list_outputs(),
        ([command, path], _) if command == "test-tone" => test_tone(path, 1),
        ([command, path, seconds], _) if command == "test-tone" => {
            match seconds.to_str().and_then(|s| s.parse::<u32>().ok()) {
                Some(seconds) => test_tone(path, seconds),
                None => return usage_error(),
            }
        }
        (_, Some(["speakers"])) => list_speakers(),
        (_, Some(["speakers", ip])) => match parse_address(ip) {
            Some(address) => list_system(address),
            None => return usage_error(),
        },
        (_, Some(["stream-tone", speaker, options @ ..])) => match parse_options(options) {
            Some((seconds, port)) => play_tone(speaker, seconds, port),
            None => return usage_error(),
        },
        (_, Some(["stream-system", speaker, options @ ..])) => match parse_live(options) {
            Some((port, buffer)) => play_system(speaker, port, buffer),
            None => return usage_error(),
        },
        ([command, rest @ ..], _) if command == "play" => match parse_music(rest) {
            Some(options) if !options.paths.is_empty() => play_music(options),
            _ => return usage_error(),
        },
        (_, Some(["--help" | "-h" | "help"])) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        (_, Some(["--version" | "-V"])) => {
            println!("ad-hoc-tunes {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        // No command, but music.
        ([first, ..], _) if Path::new(first).exists() => match parse_music(&args) {
            Some(options) => open_interface(options),
            None => return usage_error(),
        },
        _ => return usage_error(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ad-hoc-tunes: {error}");
            ExitCode::FAILURE
        }
    }
}

fn usage_error() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn parse_options(options: &[&str]) -> Option<(u32, u16)> {
    let (seconds, port) = match options {
        [] => ("10", None),
        [seconds] => (*seconds, None),
        ["--port", port] => ("10", Some(port)),
        [seconds, "--port", port] => (*seconds, Some(port)),
        _ => return None,
    };
    let seconds = seconds.parse().ok().filter(|s| (3..=600).contains(s))?;
    Some((seconds, port.map_or(Some(PORT), |port| parse_port(port))?))
}

fn parse_port(text: &str) -> Option<u16> {
    text.parse().ok().filter(|port| *port != 0)
}

fn parse_live(options: &[&str]) -> Option<(u16, Duration)> {
    let (mut port, mut buffer) = (PORT, 500);
    let (pairs, rest) = options.as_chunks();
    for [name, value] in pairs {
        match *name {
            "--port" => port = parse_port(value)?,
            "--buffer" => buffer = value.parse().ok().filter(|ms| *ms <= 5000)?,
            _ => return None,
        }
    }
    rest.is_empty()
        .then_some((port, Duration::from_millis(buffer)))
}

fn parse_live_input(line: &str) -> Option<system_stream::Input> {
    match line.trim() {
        "" => Some(system_stream::Input::Status),
        "p" => Some(system_stream::Input::PauseOrResume),
        "q" => Some(system_stream::Input::Quit),
        _ => None,
    }
}

/// What `tui` and `play` accept.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    on: Option<String>,
    port: u16,
    volume: u8,
    shuffle: bool,
    repeat: bool,
    paths: Vec<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            on: None,
            port: PORT,
            volume: FULL_VOLUME,
            shuffle: false,
            repeat: false,
            paths: Vec::new(),
        }
    }
}

fn parse_music(arguments: &[OsString]) -> Option<Options> {
    let mut options = Options::default();
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next()?.to_str();
        match argument.to_str() {
            Some("--on") => options.on = Some(value()?.to_owned()),
            Some("--port") => options.port = parse_port(value()?)?,
            Some("--volume") => options.volume = parse_volume(value()?)?,
            Some("--shuffle") => options.shuffle = true,
            Some("--repeat") => options.repeat = true,
            Some("--") => options.paths.extend(arguments.by_ref().map(PathBuf::from)),
            Some(other) if other.starts_with("--") => return None,
            _ => options.paths.push(argument.into()),
        }
    }
    Some(options)
}

/// The scene, and settings that count until the program ends.
fn parse_look(options: &[&str], settings: &mut Settings) -> Result<usize, String> {
    let mut scene = 0;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        let knob = match *option {
            "--mix" => {
                settings.set(Knob::Mix, 0, "on");
                continue;
            }
            "--every" => Knob::Every,
            "--gap" => Knob::Gap,
            "--transition" => Knob::Transition,
            "--palette" => Knob::Palette,
            "--reactivity" => Knob::All,
            "--notes" => Knob::AllNotes,
            "--bass" => Knob::AllBass,
            "--beat" => Knob::AllBeat,
            "--speed" => Knob::AllPace,
            "--speed-up" => Knob::AllSpeed,
            "--background" => Knob::Background,
            "--render" => Knob::Render,
            "--style" => Knob::Style,
            "--zoom" => Knob::Zoom,
            "--delay" => Knob::Delay,
            name => {
                scene = Show::find(name).ok_or_else(|| {
                    format!("no scene is called {name:?}; `visualize --list` names them")
                })?;
                continue;
            }
        };
        let value = options.next().copied().unwrap_or_default();
        if !settings.set(knob, 0, value) {
            return Err(format!(
                "{option} cannot be {value:?}; see `visualize --list`"
            ));
        }
        // Whoever says when to change also wants it to change.
        if matches!(knob, Knob::Every | Knob::Gap) {
            settings.set(Knob::Mix, 0, "on");
        }
    }
    Ok(scene)
}

/// A look, and any setting by its name in the file. They count until the program
/// ends.
fn parse_wallpaper(options: &[&str], settings: &mut wallpaper::Settings) -> Result<(), String> {
    let mut options = options.iter();
    while let Some(option) = options.next() {
        let (key, value) = match option.strip_prefix("--") {
            Some("mix") => ("mix", "on"),
            Some(key) => (key, options.next().copied().unwrap_or_default()),
            None => ("look", *option),
        };
        if !settings.set(key, value) {
            return Err(format!("{key} cannot be {value:?}; see `wallpaper --list`"));
        }
        // Whoever says when to change also wants it to change.
        if matches!(key, "every" | "gap" | "order") {
            settings.set("mix", "on");
        }
    }
    Ok(())
}

fn list_wallpaper() {
    println!("looks: {}\n\nsettings:", wallpaper::looks().join(", "));
    for spec in &wallpaper::SPECS {
        let values = match spec.kind {
            wallpaper::Kind::Choice(names) => names.join(", "),
            wallpaper::Kind::Seconds => {
                let seconds = |tenths: i32| tenths as f32 / 10.0;
                format!("{} to {} s", seconds(spec.min), seconds(spec.max))
            }
            wallpaper::Kind::Number(unit) => format!("{} to {}{unit}", spec.min, spec.max),
        };
        println!("  --{:<14}{values}", spec.key);
    }
}

/// The saved settings, the file to save them in again, and what was wrong.
type Loaded<T> = (T, Option<PathBuf>, Option<String>);
/// Returns the lines that made no sense as well.
type Load<T> = fn(&Path) -> io::Result<(T, Vec<String>)>;

fn load_settings() -> Loaded<Settings> {
    load_file(config::path(), config::load)
}

fn load_wallpaper() -> (Wall, Option<String>) {
    let (settings, file, notice) = load_file(config::wallpaper_path(), config::load_wallpaper);
    let wall = Wall {
        open: false,
        settings,
        file,
    };
    (wall, notice)
}

fn load_file<T: Default>(path: Option<PathBuf>, load: Load<T>) -> Loaded<T> {
    let Some(path) = path else {
        return (T::default(), None, None);
    };
    match load(&path) {
        Ok((settings, wrong)) => {
            let notice = (!wrong.is_empty()).then(|| {
                let lines = wrong.join("; ");
                format!(
                    "Ignored in {}: {}",
                    path.display(),
                    printable(Path::new(&lines))
                )
            });
            (settings, Some(path), notice)
        }
        // A file that cannot be read is not replaced either.
        Err(error) => {
            let notice = format!("Cannot read {}: {error}", path.display());
            (T::default(), None, Some(notice))
        }
    }
}

fn parse_volume(text: &str) -> Option<u8> {
    text.parse().ok().filter(|volume| *volume <= FULL_VOLUME)
}

fn parse_input(line: &str) -> Option<Input> {
    let seconds = |text: &str| text.parse().ok().map(Duration::from_secs);
    match line.trim() {
        "" => Some(Input::Status),
        "p" => Some(Input::PauseOrResume),
        "n" => Some(Input::Next),
        "b" => Some(Input::Previous),
        "q" => Some(Input::Quit),
        text => {
            if let Some(by) = text.strip_prefix('+') {
                seconds(by).map(Input::Forward)
            } else if let Some(by) = text.strip_prefix('-') {
                seconds(by).map(Input::Back)
            } else if let Some(volume) = text.strip_prefix('v') {
                parse_volume(volume.trim()).map(Input::Volume)
            } else {
                parse_time(text).map(Input::JumpTo)
            }
        }
    }
}

/// Reads `m:ss` or `h:mm:ss`.
fn parse_time(text: &str) -> Option<Duration> {
    let parts: Vec<&str> = text.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let mut total = 0u64;
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let value: u32 = part.parse().ok().filter(|v| index == 0 || *v < 60)?;
        total = total * 60 + u64::from(value);
    }
    Some(Duration::from_secs(total))
}

fn show_time(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

fn parse_address(text: &str) -> Option<SocketAddrV4> {
    text.parse::<Ipv4Addr>()
        .map(|ip| SocketAddrV4::new(ip, CONTROL_PORT))
        .or_else(|_| text.parse())
        .ok()
}

fn test_tone(path: &OsString, seconds: u32) -> Outcome {
    let rate = SampleRate::CD;
    let frames = u64::from(seconds) * u64::from(rate.hz());
    let mut out = BufWriter::new(File::create_new(path)?);
    write_test_tone(&mut out, TONE_HZ, rate, frames)?;
    Ok(out.flush()?)
}

fn list_speakers() -> Outcome {
    eprintln!("Searching for 4 seconds...");
    let mut any = false;
    let known = config::KnownSpeakers::new();
    let mut addresses = Vec::new();
    let report = find(&Search::everywhere(PORT)?, &known.get(), |speaker, home| {
        addresses.push(speaker.address);
        print_speaker(speaker, home);
        any = true;
        ControlFlow::Continue(())
    });
    known.remember(&addresses);
    explain(&report, !any);
    if any {
        Ok(())
    } else {
        Err(NOTHING_FOUND.into())
    }
}

/// Reports failures, and for an empty search also what was tried.
fn explain(report: &Report, nothing_found: bool) {
    for attempt in &report.attempts {
        if nothing_found || attempt.error.is_some() {
            eprintln!("Searched {attempt}.");
        }
    }
    if report.attempts.is_empty() {
        eprintln!("There is no active IPv4 network to search.");
    }
    for (address, error) in &report.unreachable {
        eprintln!("{address} answered the search, but: {error}");
    }
}

fn list_system(address: SocketAddrV4) -> Outcome {
    let home = household(address).map_err(|error| format!("{address}: {error}"))?;
    for speaker in home.speakers() {
        print_speaker(speaker, &home);
    }
    Ok(())
}

fn print_speaker(speaker: &Speaker, home: &Household) {
    let address = match speaker.address.port() {
        CONTROL_PORT => speaker.address.ip().to_string(),
        _ => speaker.address.to_string(),
    };
    let group = match home.grouped_with(speaker)[..] {
        [] => String::new(),
        ref rooms => format!("  (grouped with {})", rooms.join(", ")),
    };
    println!("{address:<15}  {}{group}", speaker.room);
}

/// The speaker the user named, and its system.
fn choose(wanted: &str) -> Result<(Speaker, Household), Box<dyn Error>> {
    if let Some(address) = parse_address(wanted) {
        let home = household(address).map_err(|error| format!("{address}: {error}"))?;
        let speaker = home
            .at(address)
            .cloned()
            .ok_or_else(|| format!("{address} does not list itself among its speakers"))?;
        return Ok((speaker, home));
    }

    eprintln!("Searching for {wanted:?}...");
    let is_wanted = |speaker: &Speaker| speaker.room.to_lowercase() == wanted.to_lowercase();
    let mut chosen = None;
    let mut seen = Vec::new();
    let known = config::KnownSpeakers::new().get();
    let report = find(&Search::everywhere(PORT)?, &known, |speaker, home| {
        if is_wanted(speaker) {
            chosen = Some((speaker.clone(), home.clone()));
            return ControlFlow::Break(());
        }
        seen.push(speaker.room.clone());
        ControlFlow::Continue(())
    });
    let Some((speaker, home)) = chosen else {
        explain(&report, seen.is_empty());
        return Err(match seen[..] {
            [] => NOTHING_FOUND.to_owned(),
            _ => format!(
                "no speaker is called {wanted:?}. Found: {}",
                seen.join(", ")
            ),
        }
        .into());
    };
    if home.speakers().filter(|other| is_wanted(other)).count() > 1 {
        return Err(format!("several speakers are called {wanted:?}; use an IP address").into());
    }
    Ok((speaker, home))
}

/// Finds the speaker, says what will play, and returns its group's coordinator.
fn coordinator_of(wanted: &str) -> Result<Speaker, Box<dyn Error>> {
    let (speaker, home) = choose(wanted)?;
    let coordinator = home.coordinator(&speaker).ok_or(NO_COORDINATOR)?;
    println!("Speaker: {} at {}", speaker.room, speaker.address.ip());
    let group = home.grouped_with(&speaker);
    if !group.is_empty() {
        println!("Its group will play too: {}", group.join(", "));
    }
    Ok(coordinator.clone())
}

/// Reads commands from the terminal until it is closed.
fn typed<T: Send + 'static>(parse: fn(&str) -> Option<T>, help: &'static str) -> mpsc::Receiver<T> {
    let (sender, input) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lines().map_while(Result::ok) {
            match parse(&line) {
                Some(input) => {
                    if sender.send(input).is_err() {
                        return;
                    }
                }
                None => println!("{help}"),
            }
        }
    });
    input
}

fn play_system(wanted: &str, port: u16, buffer: Duration) -> Outcome {
    // Without a sound service there is no point in looking for the speaker.
    let service = capture::service()?;
    let coordinator = coordinator_of(wanted)?;
    println!("Type a command and press Enter:\n{LIVE_CONTROLS}");
    let target = Target {
        coordinator: coordinator.address,
        port,
        rate: SampleRate::new(LIVE_RATE).ok_or("no sample rate")?,
        buffer,
        timing: Timing::default(),
    };
    let input = typed(parse_live_input, LIVE_CONTROLS);
    // For the visualizer, which may run in another terminal.
    let telling = SpeakerDelay::new().map(Telling);
    let mut said: Option<Duration> = None;
    Ok(stream_system(&service, target, &input, |notice| {
        use system_stream::Notice;
        if let Some(Telling(telling)) = &telling {
            match &notice {
                Notice::Delay(delay) => {
                    if let Err(error) = telling.tell(*delay) {
                        eprintln!("  Cannot tell the visualizer about the delay: {error}");
                    }
                }
                Notice::Paused | Notice::Stopped(_) => telling.withdraw(),
                _ => {}
            }
        }
        // The visualizer follows every small change; a reader need not.
        if let Notice::Delay(delay) = notice {
            if said.is_some_and(|said| said.abs_diff(delay) < WORTH_SAYING) {
                return;
            }
            said = Some(delay);
        }
        show_live(&notice);
    })?)
}

fn show_live(notice: &system_stream::Notice) {
    use system_stream::Notice;
    match notice {
        Notice::Output(name) => println!("Sending what plays on {name}."),
        Notice::Playing => println!("  The speaker is playing."),
        Notice::Delay(delay) => println!(
            "  The speaker is {:.1} s behind the computer. The visualizer waits for it.",
            delay.as_secs_f64()
        ),
        Notice::Paused => println!("  Paused."),
        Notice::Stopped(Failure::StoppedEarly) => {
            println!("  The speaker stopped. Type p to start again.");
        }
        Notice::Stopped(failure) => {
            eprintln!("  Stopped: {failure}. Type p to start again.");
        }
        Notice::Status(status) => {
            println!(
                "  {}. {} Lost to a slow network: {:.1} s.",
                if status.streaming {
                    "Streaming"
                } else {
                    "Not streaming"
                },
                if status.heard {
                    "The computer is playing sound."
                } else {
                    "The computer has been silent since the last check."
                },
                status.lost.as_secs_f64(),
            );
        }
    }
}

fn list_outputs() -> Outcome {
    for sink in output::sinks(&output::service()?)? {
        let mark = if sink.is_default { "*" } else { " " };
        // The names that Windows and macOS use are only good for telling twins apart.
        let (first, second) = if cfg!(any(windows, target_os = "macos")) {
            (sink.description, sink.name)
        } else {
            (sink.name, sink.description)
        };
        println!("{mark} {first}  ({second})");
    }
    Ok(())
}

/// This computer's output with that name or description, or its default one.
fn on_computer(wanted: Option<&str>) -> Result<Option<Choice>, output::Error> {
    let service = output::service()?;
    // Nobody would hear music on an output that was left behind.
    let _ = detour::recover();
    let Some(wanted) = wanted else {
        return Ok(Some(Choice::computer(&service)));
    };
    let is_wanted = |text: &str| text.to_lowercase() == wanted.to_lowercase();
    Ok(output::sinks(&service)?
        .into_iter()
        .find(|sink| is_wanted(&sink.name) || is_wanted(&sink.description))
        .map(|sink| Choice::sink(&service, sink)))
}

/// Where to play: an output of this computer, or else a speaker.
fn place(on: Option<&str>, port: u16) -> Result<Choice, Box<dyn Error>> {
    match (on, on_computer(on)) {
        (_, Ok(Some(choice))) => Ok(choice),
        (Some(wanted), _) => {
            let (speaker, home) = choose(wanted)?;
            Ok(Choice::speaker(&speaker, &home, port).ok_or(NO_COORDINATOR)?)
        }
        (None, Err(error)) => Err(error.into()),
        (None, Ok(None)) => Err("this computer has no output".into()),
    }
}

fn read_music(paths: &[PathBuf]) -> Vec<PathBuf> {
    let (files, failures) = collect(paths);
    for (path, error) in failures {
        eprintln!("Cannot read {}: {error}", printable(&path));
    }
    files
}

fn list_scenes() {
    println!("scenes:");
    for scene in &SCENES {
        println!("  {:<12} {}", scene.name, scene.about);
    }
    println!("palettes:");
    for palette in Palette::ALL {
        println!("  {}", palette.name());
    }
    println!("transitions:");
    for transition in Transition::ALL {
        println!("  {}", transition.name());
    }
}

fn need_terminal() -> Outcome {
    if io::stdout().is_terminal() && io::stdin().is_terminal() {
        Ok(())
    } else {
        Err("the interface needs a terminal; `play` works without one".into())
    }
}

/// Begins with the visualizer or, without a scene, with the wallpaper.
fn open_full_screen(
    scene: Option<usize>,
    (settings, settings_file, notice): Loaded<Settings>,
    wall: Wall,
) -> Outcome {
    need_terminal()?;
    Ok(tui::run(Setup {
        files: Vec::new(),
        title: "Music".into(),
        open: false,
        folder: music_folder(),
        place: place(None, PORT).ok(),
        port: PORT,
        volume: FULL_VOLUME,
        shuffle: false,
        repeat: false,
        visualizer: scene,
        settings,
        settings_file,
        wall,
        notice,
    })?)
}

fn open_interface(options: Options) -> Outcome {
    need_terminal()?;
    let open = !options.paths.is_empty();
    let title = match &options.paths[..] {
        [] => "Music".into(),
        [path] => printable(path.file_name().map_or(path.as_path(), Path::new)),
        _ => "Queue".into(),
    };
    let place = match &options.on {
        Some(on) => Some(place(Some(on), options.port)?),
        // The list can be looked at without any sound service.
        None => place(None, options.port).ok(),
    };
    let (settings, settings_file, notice) = load_settings();
    let (wall, wall_notice) = load_wallpaper();
    Ok(tui::run(Setup {
        files: read_music(&options.paths),
        title,
        open,
        folder: music_folder(),
        place,
        port: options.port,
        volume: options.volume,
        shuffle: options.shuffle,
        repeat: options.repeat,
        visualizer: None,
        settings,
        settings_file,
        wall,
        notice: notice.or(wall_notice),
    })?)
}

/// What the interface reads when the user asks for the music folder.
fn music_folder() -> Vec<PathBuf> {
    let home = std::env::home_dir();
    home.map(|home| home.join("Music")).into_iter().collect()
}

fn play_music(mut options: Options) -> Outcome {
    // The first form of this command: `play <speaker> <file>...`.
    if options.on.is_none()
        && options.paths.len() > 1
        && let Some(name) = options.paths[0].to_str().map(str::to_owned)
        && !options.paths[0].exists()
    {
        options.on = Some(name);
        options.paths.remove(0);
    }
    let files = read_music(&options.paths);
    if files.is_empty() {
        return Err("no music files found".into());
    }
    let choice = place(options.on.as_deref(), options.port)?;
    println!("Playing on: {} ({})", choice.name, choice.detail);
    let total = files.len();
    println!("Type a command and press Enter:\n{CONTROLS}");

    let input = typed(parse_input, CONTROLS);
    let mut plan = Plan::new(files);
    if options.shuffle {
        plan.order = shuffled(total, None);
    }
    plan.repeat = options.repeat;
    plan.volume = options.volume;
    let player = Player::new(plan, choice.place, Timing::default(), |notice| {
        show(&notice, total);
    })?;
    match player.run(&input)? {
        0 => Err("none of the files could be played".into()),
        _ => Ok(()),
    }
}

fn show(notice: &Notice<'_>, total: usize) {
    match notice {
        Notice::Track { number, track } => println!(
            "[{number}/{total}] {} ({})",
            track.label(),
            show_time(track.duration())
        ),
        Notice::Playing(position) => println!("  Playing from {}.", show_time(*position)),
        Notice::Paused(position) => println!("  Paused at {}.", show_time(*position)),
        Notice::Status {
            track,
            position,
            paused,
            ..
        } => println!(
            "  {} / {}{}",
            show_time(*position),
            show_time(track.duration()),
            if *paused { ", paused" } else { "" }
        ),
        Notice::Unplayable { file, reason, .. } => {
            eprintln!("Skipped {}: {reason}", printable(file));
        }
        Notice::Damaged(pieces) => {
            eprintln!("  The file is damaged: {pieces} pieces were replaced by silence.");
        }
        Notice::CutShort(reason) => eprintln!("  The track was cut short: {reason}."),
        Notice::NoVolume => println!("  Set a speaker's volume on the speaker or in its app."),
    }
}

/// A path without characters that could control the terminal.
fn printable(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn play_tone(wanted: &str, seconds: u32, port: u16) -> Outcome {
    let coordinator = coordinator_of(wanted)?;
    stream_tone(
        coordinator.address,
        port,
        seconds,
        Timing::default(),
        |delivery| {
            println!(
                "{}",
                match delivery {
                    Delivery::Offered => "Stream offered.",
                    Delivery::AcceptedButNotFetched => {
                        "Speaker accepted the stream. Waiting for it to connect..."
                    }
                    Delivery::ConnectedWithoutData => "Speaker connected.",
                    Delivery::Flowing => "Sending audio.",
                    Delivery::FlowingAndReportedPlaying => {
                        "Sending audio, and the speaker reports PLAYING."
                    }
                }
            );
        },
    )?;
    println!("Finished. Only you can confirm that it was audible.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_options() {
        let ms = Duration::from_millis;
        for (options, expected) in [
            (&[][..], Some((5901, ms(500)))),
            (&["--buffer", "0"], Some((5901, ms(0)))),
            (&["--buffer", "2000", "--port", "7"], Some((7, ms(2000)))),
            (&["--buffer", "5001"], None),
            (&["--buffer"], None),
            (&["2000"], None),
        ] {
            assert_eq!(parse_live(options), expected, "{options:?}");
        }
    }

    #[test]
    fn music_options() {
        let parse = |line: &str| {
            let words: Vec<OsString> = line.split(' ').map(OsString::from).collect();
            parse_music(&words)
        };
        let expected = Options {
            on: Some("Gallery".into()),
            volume: 30,
            shuffle: true,
            paths: vec!["a.mp3".into(), "--on".into()],
            ..Options::default()
        };
        let line = "a.mp3 --on Gallery --volume 30 --shuffle -- --on";
        assert_eq!(parse(line), Some(expected));
        for wrong in ["--on", "--volume 101", "--port 0 a", "--loud a"] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn visualizer_options() {
        let parse = |line: &str| {
            let mut settings = Settings::default();
            let words: Vec<&str> = line.split_whitespace().collect();
            parse_look(&words, &mut settings).map(|scene| (scene, settings))
        };
        assert_eq!(parse(""), Ok((0, Settings::default())));
        let line = "Mandelbrot --gap 1.5 --every off --palette amber --reactivity 150";
        let (scene, settings) = parse(line).unwrap();
        assert_eq!(SCENES[scene].name, "mandelbrot");
        assert!(settings.is_on(Knob::Mix, 0) && settings.palette() == Palette::Amber);
        assert_eq!(settings.seconds(Knob::Gap), 1.5);
        assert_eq!(settings.get(Knob::All, 0), 150);
        for wrong in [
            "cube",
            "--palette",
            "--palette mud",
            "--gap 99",
            "--every x",
        ] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn typed_commands() {
        let seconds = Duration::from_secs;
        for (line, input) in [
            ("p", Some(Input::PauseOrResume)),
            (" n ", Some(Input::Next)),
            ("", Some(Input::Status)),
            ("+30", Some(Input::Forward(seconds(30)))),
            ("-5", Some(Input::Back(seconds(5)))),
            ("1:05", Some(Input::JumpTo(seconds(65)))),
            ("v 40", Some(Input::Volume(40))),
            ("v101", None),
            ("90:00", Some(Input::JumpTo(seconds(5400)))),
            ("1:00:01", Some(Input::JumpTo(seconds(3601)))),
            ("90", None),
            ("1:60", None),
            ("1:", None),
            ("--5", None),
            ("1:+5", None),
            ("play", None),
        ] {
            assert_eq!(parse_input(line), input, "{line:?}");
        }
        assert_eq!(show_time(seconds(65)), "1:05");
        assert_eq!(show_time(seconds(3601)), "1:00:01");
    }
}
