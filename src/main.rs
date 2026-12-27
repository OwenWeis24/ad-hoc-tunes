use std::ffi::OsString;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::process::ExitCode;

use ad_hoc_tunes::domain::SampleRate;
use ad_hoc_tunes::test_tone::write_test_tone;

const USAGE: &str = "\
usage: ad-hoc-tunes test-tone <new-file.wav> [seconds]

Writes a labelled 440 Hz test signal through the audio pipeline.
Playback, capture, network output and the terminal interface are not built yet.";

const TONE_HZ: f64 = 440.0;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [command, path] if command == "test-tone" => test_tone(path, 1),
        [command, path, seconds] if command == "test-tone" => {
            match seconds.to_str().and_then(|s| s.parse::<u32>().ok()) {
                Some(seconds) => test_tone(path, seconds),
                None => return usage_error(),
            }
        }
        [flag] if flag == "--help" => {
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

fn test_tone(path: &OsString, seconds: u32) -> std::io::Result<()> {
    let rate = SampleRate::CD;
    let frames = u64::from(seconds) * u64::from(rate.hz());
    let mut out = BufWriter::new(File::create_new(path)?);
    write_test_tone(&mut out, TONE_HZ, rate, frames)?;
    out.flush()
}
