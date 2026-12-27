use std::error::Error;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ad_hoc_tunes::capture;
use ad_hoc_tunes::cast::{Failure, Timing};
use ad_hoc_tunes::discovery::Search;
use ad_hoc_tunes::domain::SampleRate;
use ad_hoc_tunes::media::collect;
use ad_hoc_tunes::player::{Input, Notice, Player};
use ad_hoc_tunes::sonos::{CONTROL_PORT, Household, Report, Speaker, find, household};
use ad_hoc_tunes::stream::Delivery;
use ad_hoc_tunes::system_stream::{self, Target, stream_system};
use ad_hoc_tunes::test_tone::write_test_tone;
use ad_hoc_tunes::tone_stream::stream_tone;

const USAGE: &str = "\
usage:
  ad-hoc-tunes speakers [ip]
      Lists Sonos speakers with their IP addresses. If the search finds none,
      give the IP of any one speaker: it knows all the others.
  ad-hoc-tunes play <name-or-ip> [--port <port>] <file-or-folder>...
      Plays music files on one speaker: MP3, FLAC, WAV, Ogg Vorbis, Opus and
      M4A (AAC-LC or ALAC). A folder stands for all the music inside it. While
      it plays, type a command and press Enter; `?` lists the commands.
  ad-hoc-tunes stream-system <name-or-ip> [--port <port>] [--buffer <ms>]
      Plays everything this computer plays on one speaker, until you quit. The
      speaker runs behind the computer by at least the buffer (0 to 5000
      milliseconds, default 500). Raise it if the sound breaks up.
  ad-hoc-tunes stream-tone <name-or-ip> [seconds] [--port <port>]
      Plays a 440 Hz test tone on one speaker (3 to 600 seconds, default 10).
      This replaces what the speaker is playing and does not change its volume.
      The speaker fetches the audio from this machine on TCP port 5901.
  ad-hoc-tunes test-tone <new-file.wav> [seconds]
      Writes the same tone to a file.

Spotify and the terminal interface are not built yet.";

const CONTROLS: &str = "  p        pause or resume
  n        next track
  b        back to the start of the track, or to the previous one
  +30 -10  forward or back by seconds
  1:30     go to that time
  Enter    show the position
  q        stop and quit";

const LIVE_CONTROLS: &str = "  p      pause or resume
  Enter  show the state
  q      stop and quit";
/// PipeWire's usual rate, and one that Sonos accepts.
const LIVE_RATE: u32 = 48_000;

const TONE_HZ: f64 = 440.0;
/// One number for both directions a firewall must allow: search replies (UDP)
/// and the audio stream (TCP).
const PORT: u16 = 5901;

const NOTHING_FOUND: &str = "\
no Sonos speakers found. If you know one speaker's IP, try `ad-hoc-tunes speakers <ip>`:
it needs no search and lists every speaker. See \"When it does not work\" in README.md.";

type Outcome = Result<(), Box<dyn Error>>;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let words: Option<Vec<&str>> = args.iter().map(|arg| arg.to_str()).collect();
    let result = match (args.as_slice(), words.as_deref()) {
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
        ([command, speaker, rest @ ..], _) if command == "play" => {
            match (speaker.to_str(), parse_music(rest)) {
                (Some(speaker), Some((port, paths))) => play_music(speaker, port, &paths),
                _ => return usage_error(),
            }
        }
        (_, Some(["--help"])) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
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

fn parse_music(arguments: &[OsString]) -> Option<(u16, Vec<PathBuf>)> {
    let (port, paths) = match arguments {
        [option, port, paths @ ..] if option == "--port" => (parse_port(port.to_str()?)?, paths),
        paths => (PORT, paths),
    };
    let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    (!paths.is_empty()).then_some((port, paths))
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
    let report = find(&Search::everywhere(PORT)?, |speaker, home| {
        print_speaker(speaker, home);
        any = true;
        ControlFlow::Continue(())
    });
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
    let report = find(&Search::everywhere(PORT)?, |speaker, home| {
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
    let coordinator = home
        .coordinator(&speaker)
        .ok_or("the speaker's group has no reachable coordinator")?;
    println!("Speaker: {} at {}", speaker.room, speaker.address.ip());
    let group = home.grouped_with(&speaker);
    if !group.is_empty() {
        println!("Its group will play too: {}", group.join(", "));
    }
    Ok(coordinator.clone())
}

/// Reads commands from the terminal until it is closed.
fn typed<T: Copy + Send + 'static>(
    parse: fn(&str) -> Option<T>,
    help: &'static str,
) -> mpsc::Receiver<T> {
    let (sender, input) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lines().map_while(Result::ok) {
            match parse(&line) {
                Some(input) if sender.send(input).is_ok() => {}
                Some(_) => return,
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
    Ok(stream_system(&service, target, &input, |notice| {
        show_live(&notice)
    })?)
}

fn show_live(notice: &system_stream::Notice) {
    use system_stream::Notice;
    match notice {
        Notice::Output(name) => println!("Sending what plays on {name}."),
        Notice::Playing => println!("  The speaker is playing."),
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

fn play_music(wanted: &str, port: u16, paths: &[PathBuf]) -> Outcome {
    let (files, failures) = collect(paths);
    for (path, error) in failures {
        eprintln!("Cannot read {}: {error}", printable(&path));
    }
    if files.is_empty() {
        return Err("no music files found".into());
    }
    let coordinator = coordinator_of(wanted)?;
    let total = files.len();
    println!("Type a command and press Enter:\n{CONTROLS}");

    let input = typed(parse_input, CONTROLS);
    let player = Player::new(
        files,
        coordinator.udn,
        coordinator.address,
        port,
        Timing::default(),
        |notice| show(&notice, total),
    )?;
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
        } => println!(
            "  {} / {}{}",
            show_time(*position),
            show_time(track.duration()),
            if *paused { ", paused" } else { "" }
        ),
        Notice::Unplayable { file, reason } => {
            eprintln!("Skipped {}: {reason}", printable(file));
        }
        Notice::Damaged(pieces) => {
            eprintln!("  The file is damaged: {pieces} pieces were replaced by silence.");
        }
        Notice::CutShort(reason) => eprintln!("  The track was cut short: {reason}."),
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
    fn typed_commands() {
        let seconds = Duration::from_secs;
        for (line, input) in [
            ("p", Some(Input::PauseOrResume)),
            (" n ", Some(Input::Next)),
            ("", Some(Input::Status)),
            ("+30", Some(Input::Forward(seconds(30)))),
            ("-5", Some(Input::Back(seconds(5)))),
            ("1:05", Some(Input::JumpTo(seconds(65)))),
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
