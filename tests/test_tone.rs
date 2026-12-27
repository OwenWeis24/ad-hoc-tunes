//! Runs the real binary and decodes its output with an independent reader.

use std::path::PathBuf;
use std::process::{Command, Output};

struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str) -> Self {
        let name = format!("ad-hoc-tunes-{}-{name}.wav", std::process::id());
        Self(std::env::temp_dir().join(name))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn run(file: &TempFile, seconds: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ad-hoc-tunes"))
        .arg("test-tone")
        .arg(&file.0)
        .arg(seconds)
        .output()
        .unwrap()
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

#[test]
fn output_has_the_right_format_duration_and_signal() {
    let file = TempFile::new("signal");
    let output = run(&file, "2");
    assert!(output.status.success(), "{output:?}");
    let wav = std::fs::read(&file.0).unwrap();

    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(u32_at(&wav, 4) as usize, wav.len() - 8);
    assert_eq!(u32_at(&wav, 40) as usize, wav.len() - 44);
    assert_eq!((u16_at(&wav, 20), u16_at(&wav, 22)), (1, 2));
    assert_eq!((u32_at(&wav, 24), u32_at(&wav, 28)), (44_100, 176_400));
    assert_eq!((u16_at(&wav, 32), u16_at(&wav, 34)), (4, 16));

    let frames: Vec<[i16; 2]> = wav[44..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| [u16_at(b, 0) as i16, u16_at(b, 2) as i16])
        .collect();
    assert_eq!(frames.len(), 88_200);
    assert!(frames.iter().all(|[l, r]| l == r));

    let peak = frames.iter().map(|[l, _]| l.unsigned_abs()).max().unwrap();
    assert!((8_190..=8_193).contains(&peak), "peak {peak}");
    let rising = frames
        .windows(2)
        .filter(|w| w[0][0] < 0 && w[1][0] >= 0)
        .count();
    assert!((879..=880).contains(&rising), "{rising} cycles in 2 s");
    let largest_step = frames
        .windows(2)
        .map(|w| (i32::from(w[1][0]) - i32::from(w[0][0])).abs())
        .max()
        .unwrap();
    assert!(largest_step <= 515, "discontinuity of {largest_step}");
}

#[test]
fn existing_file_is_not_overwritten() {
    let file = TempFile::new("existing");
    std::fs::write(&file.0, "keep").unwrap();
    assert_eq!(run(&file, "1").status.code(), Some(1));
    assert_eq!(std::fs::read(&file.0).unwrap(), b"keep");
}

#[test]
fn bad_arguments_exit_with_usage() {
    let file = TempFile::new("args");
    let output = run(&file, "-1");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).starts_with("usage:"));
    assert!(!file.0.exists());
}
