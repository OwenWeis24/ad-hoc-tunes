use std::error::Error;
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::ops::ControlFlow;
use std::process::ExitCode;

use ad_hoc_tunes::discovery::Search;
use ad_hoc_tunes::domain::SampleRate;
use ad_hoc_tunes::sonos::{CONTROL_PORT, Household, Report, Speaker, find, household};
use ad_hoc_tunes::stream::Delivery;
use ad_hoc_tunes::test_tone::write_test_tone;
use ad_hoc_tunes::tone_stream::{Timing, stream_tone};

const USAGE: &str = "\
usage:
  ad-hoc-tunes speakers [ip]
      Lists Sonos speakers with their IP addresses. If the search finds none,
      give the IP of any one speaker: it knows all the others.
  ad-hoc-tunes stream-tone <name-or-ip> [seconds] [--port <port>]
      Plays a 440 Hz test tone on one speaker (3 to 600 seconds, default 10).
      This replaces what the speaker is playing and does not change its volume.
      The speaker fetches the audio from this machine on TCP port 5901.
  ad-hoc-tunes test-tone <new-file.wav> [seconds]
      Writes the same tone to a file.

Music playback, capture and the terminal interface are not built yet.";

const TONE_HZ: f64 = 440.0;
/// One number for both directions a firewall must allow: search replies (UDP)
/// and the audio stream (TCP).
const PORT: u16 = 5901;

const NOTHING_FOUND: &str = "\
no Sonos speakers found. If you know one speaker's IP, try `ad-hoc-tunes speakers <ip>`:
it needs no search and lists every speaker. See \"When the search finds nothing\" in README.md.";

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
    let port = port.map_or(Some(PORT), |port| port.parse().ok().filter(|p| *p != 0))?;
    Some((seconds, port))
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

fn play_tone(wanted: &str, seconds: u32, port: u16) -> Outcome {
    let (speaker, home) = choose(wanted)?;
    let coordinator = home
        .coordinator(&speaker)
        .ok_or("the speaker's group has no reachable coordinator")?;
    println!("Speaker: {} at {}", speaker.room, speaker.address.ip());
    let group = home.grouped_with(&speaker);
    if !group.is_empty() {
        println!("Its group will play too: {}", group.join(", "));
    }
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
