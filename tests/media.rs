//! Real encoded files, compared with the signal they were made from.

use std::f64::consts::TAU;
use std::path::{Path, PathBuf};

use ad_hoc_tunes::audio::Frame;
use ad_hoc_tunes::media::{Error, Track};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/audio")
        .join(name)
}

fn temporary(name: &str, bytes: &[u8]) -> PathBuf {
    let name = format!("ad-hoc-tunes-{}-{name}", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// The signal in every fixture: left rises from 300 Hz by 1000 Hz per second,
/// right stays at 440 Hz.
fn signal(rate: u32, frames: usize) -> Vec<Frame> {
    (0..frames)
        .map(|i| {
            let t = i as f64 / f64::from(rate);
            Frame {
                left: (0.4 * (TAU * (300.0 * t + 500.0 * t * t)).sin()) as f32,
                right: (0.2 * (TAU * 440.0 * t).sin()) as f32,
            }
        })
        .collect()
}

fn read(track: &Track, from: u64) -> (Vec<Frame>, Option<Error>, u64) {
    let mut reader = track.read_from(from).unwrap();
    let mut all = Vec::new();
    loop {
        match reader.next_block() {
            Ok(Some(block)) => all.extend_from_slice(block),
            Ok(None) => return (all, None, reader.damaged()),
            Err(error) => return (all, Some(error), reader.damaged()),
        }
    }
}

/// Loudness of the difference relative to the signal, for both channels.
fn error_db(got: &[Frame], expected: &[Frame]) -> f64 {
    let power = |frames: &mut dyn Iterator<Item = (f32, f32)>| {
        frames.fold(0.0, |sum, (l, r)| {
            sum + f64::from(l).powi(2) + f64::from(r).powi(2)
        })
    };
    let pairs = got.iter().zip(expected);
    let difference = power(&mut pairs.map(|(g, e)| (g.left - e.left, g.right - e.right)));
    let reference = power(&mut expected[..got.len()].iter().map(|e| (e.left, e.right)));
    10.0 * (difference / reference).log10()
}

fn wav(rate: u32, bits: u16, channels: u16, data: &[u8]) -> Vec<u8> {
    let align = channels * bits / 8;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(channels.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * u32::from(align)).to_le_bytes());
    out.extend(align.to_le_bytes());
    out.extend(bits.to_le_bytes());
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

fn wav16(rate: u32, frames: &[Frame]) -> Vec<u8> {
    let data: Vec<u8> = frames.iter().flat_map(|frame| frame.to_s16le()).collect();
    wav(rate, 16, 2, &data)
}

#[test]
fn every_format_decodes_to_its_original_signal_from_any_position() {
    // File, label, length, undeclared encoder delay, largest error in dB.
    for (name, label, frames, delay, limit) in [
        ("tone.flac", "tone.flac", 88_200, 0, -85.0),
        ("alac.m4a", "alac.m4a", 88_200, 0, -85.0),
        ("tagged.mp3", "Test Artist - Rising Tone", 88_200, 0, -25.0),
        ("bare.mp3", "bare.mp3", 89_856, 1_105, -25.0),
        ("tone.ogg", "Test Artist - Rising Tone", 88_200, 0, -25.0),
        ("tone.opus", "Rising Tone", 96_000, 0, -25.0),
        ("tone.m4a", "tone.m4a", 91_136, 2_112, -25.0),
        ("tone.aac", "tone.aac", 91_136, 2_112, -25.0),
    ] {
        let track = Track::open(&fixture(name)).unwrap();
        assert_eq!((track.label(), track.frames()), (label, frames), "{name}");
        let (all, error, damaged) = read(&track, 0);
        assert_eq!((error, damaged), (None, 0), "{name}");
        assert_eq!(all.len() as u64, frames, "{name}");

        // One frame of misalignment alone would be an error of about -15 dB.
        let rate = track.rate().hz();
        let expected = signal(rate, 80_000);
        let error = error_db(&all[delay..][..80_000], &expected);
        assert!(error < limit, "{name}: {error} dB");

        for from in [1, 5_000, 30_001, 70_007] {
            let (part, error, _) = read(&track, from);
            let expected = &all[from as usize..];
            assert_eq!((part.len(), error), (expected.len(), None), "{name}");
            // Only Opus differs at all, below what 16 bits can hold.
            let difference = error_db(&part, expected);
            assert!(difference < -85.0, "{name} from {from}: {difference} dB");
        }
    }
}

#[test]
fn sixteen_bit_audio_is_unchanged() {
    let pcm = |path: &Path| {
        let (frames, ..) = read(&Track::open(path).unwrap(), 0);
        wav16(44_100, &frames)
    };
    let from_flac = pcm(&fixture("tone.flac"));
    assert_eq!(from_flac, wav16(44_100, &signal(44_100, 88_200)));

    let path = temporary("same.wav", &from_flac);
    assert!(pcm(&path) == from_flac);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn high_rates_are_lowered_exactly_in_place_and_mono_plays_on_both_sides() {
    let path = temporary("96k.wav", &wav16(96_000, &signal(96_000, 96_001)));
    let track = Track::open(&path).unwrap();
    assert_eq!((track.rate().hz(), track.frames()), (48_000, 48_001));
    let (all, error, _) = read(&track, 0);
    assert_eq!((all.len(), error), (48_001, None));
    let inside = 100..47_900;
    let expected = signal(48_000, 48_001);
    let difference = error_db(&all[inside.clone()], &expected[inside]);
    assert!(difference < -75.0, "{difference} dB");
    for from in [3, 20_011] {
        assert!(read(&track, from).0 == all[from as usize..], "from {from}");
    }
    std::fs::remove_file(path).unwrap();

    let path = temporary("mono.wav", &wav(22_050, 16, 1, &[0, 64, 0, 192]));
    let (all, ..) = read(&Track::open(&path).unwrap(), 0);
    let sides: Vec<_> = all.iter().map(|f| (f.left, f.right)).collect();
    assert_eq!(sides, [(0.5, 0.5), (-0.5, -0.5)]);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn unplayable_files_say_why() {
    let six = wav(48_000, 16, 6, &[0; 1200]);
    let odd = wav(50_000, 16, 2, &[0; 1200]);
    for (name, bytes, reason) in [
        ("empty.mp3", &b""[..], "not a supported audio file"),
        (
            "text.flac",
            b"this is not music",
            "not a supported audio file",
        ),
        ("silent.wav", &wav(44_100, 16, 2, &[]), "no audio"),
        ("six.wav", &six, "6 channels"),
        ("odd.wav", &odd, "sample rate 50000"),
    ] {
        let path = temporary(name, bytes);
        let error = Track::open(&path).unwrap_err().to_string();
        std::fs::remove_file(path).unwrap();
        assert!(error.contains(reason), "{name}: {error}");
    }
    assert!(Track::open(Path::new("/nonexistent.mp3")).is_err());
    assert!(Track::open(&std::env::temp_dir()).is_err());
}

#[test]
fn a_cut_file_ends_early() {
    let good = std::fs::read(fixture("tone.flac")).unwrap();
    let path = temporary("cut.flac", &good[..good.len() / 2]);
    let track = Track::open(&path).unwrap();
    assert_eq!(track.frames(), 88_200, "the header still states the length");
    let (all, ..) = read(&track, 0);
    assert!((20_000..70_000).contains(&all.len()), "{}", all.len());
    std::fs::remove_file(path).unwrap();
}

/// Every file with bytes changed or removed must end in audio or an error,
/// never in a crash or an endless loop.
fn damage(name: &str, rounds: usize) -> (u32, u64) {
    let mut random = 1u64;
    let mut next = |below: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % below as u64) as usize
    };
    let (mut opened, mut damaged) = (0, 0);
    let good = std::fs::read(fixture(name)).unwrap();
    for round in 0..rounds {
        let mut bytes = good.clone();
        for _ in 0..=next(8) {
            // Half the rounds hit the headers.
            let reach = if round % 2 == 0 { 600 } else { bytes.len() };
            let at = next(reach);
            bytes[at] = next(256) as u8;
        }
        if round % 4 == 3 {
            bytes.truncate(next(good.len()));
        }
        let path = temporary(&format!("bad-{name}"), &bytes);
        if let Ok(track) = Track::open(&path) {
            opened += 1;
            for from in [0, track.frames() / 2] {
                if let Ok(mut reader) = track.read_from(from) {
                    while let Ok(Some(_)) = reader.next_block() {}
                    damaged += reader.damaged();
                }
            }
        }
        std::fs::remove_file(path).unwrap();
    }
    (opened, damaged)
}

#[test]
fn damaged_files_never_crash() {
    let results: Vec<_> = std::thread::scope(|scope| {
        [
            "tone.flac",
            "alac.m4a",
            "tagged.mp3",
            "bare.mp3",
            "tone.ogg",
            "tone.opus",
            "tone.m4a",
            "tone.aac",
        ]
        .map(|name| scope.spawn(move || damage(name, 40)))
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect()
    });
    let opened: u32 = results.iter().map(|(opened, _)| opened).sum();
    assert!(opened > 100, "{results:?}");
    assert!(results.iter().any(|(_, damaged)| *damaged > 0));
}
