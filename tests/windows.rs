//! The sound of a real Windows computer. The tests are ignored by default: they need
//! an output, and mute it for moments. What they play is nearly silent, and they
//! leave every output as it was.
#![cfg(windows)]

mod mock;

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ad_hoc_tunes::audio::Frame;
use ad_hoc_tunes::capture::Capture;
use ad_hoc_tunes::cast::Timing;
use ad_hoc_tunes::detour::{Detour, recover};
use ad_hoc_tunes::domain::SampleRate;
use ad_hoc_tunes::output::{change_volume, service, sinks};
use ad_hoc_tunes::player::{Error, Input, Notice, Place, Plan, Player};
use ad_hoc_tunes::stream::wav_header;
use ad_hoc_tunes::system_stream::{self, Target, stream_system};
use ad_hoc_tunes::winaudio::{Endpoint, Loopback, Passer};
use mock::{Behaviour, Mock};
use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

const PROGRAM: &str = env!("CARGO_BIN_EXE_ad-hoc-tunes");
/// About -44 dB.
const LOUDNESS: f64 = 200.0;
/// Less than that by far, and more than any rounding.
const AUDIBLE: f32 = 0.001;
/// So low that nobody hears the tone, and what a recording of such an output still
/// shows at least: some are recorded after their volume.
const LOW: f32 = 0.1;
const FAINT: f32 = 0.000_05;

/// They all use the default output. One that failed does not stop the others.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn rate() -> SampleRate {
    SampleRate::new(48_000).unwrap()
}

/// Remembers which outputs are muted, and how loud each is.
struct AsBefore(Vec<(String, bool, f32)>);

impl AsBefore {
    fn now() -> Self {
        let all = Endpoint::all().unwrap();
        let state = |output: &Endpoint| {
            let (muted, volume) = (output.is_muted().unwrap(), output.volume().unwrap());
            (output.id().unwrap(), muted, volume)
        };
        Self(all.iter().map(state).collect())
    }

    fn set_muted(&self, muted: bool) {
        for (id, ..) in &self.0 {
            let output = Endpoint::find(id).unwrap();
            // Nobody should hear this, and a recording does not notice.
            output.set_volume(0.0).unwrap();
            output.set_muted(muted).unwrap();
        }
    }
}

impl Drop for AsBefore {
    fn drop(&mut self) {
        for (id, muted, volume) in &self.0 {
            let output = Endpoint::find(id).unwrap();
            output.set_volume(*volume).unwrap();
            output.set_muted(*muted).unwrap();
        }
    }
}

/// A file with a quiet tone that is removed again.
struct Tone(PathBuf);

impl Tone {
    fn new(name: &str, seconds: u32) -> Self {
        let name = format!("tunes-win-{}-{name}.wav", std::process::id());
        let path = std::env::temp_dir().join(name);
        let frames = seconds * 48_000;
        let mut wav = wav_header(rate(), frames.into()).unwrap().to_vec();
        for number in 0..frames {
            let angle = f64::from(number) * 440.0 / 48_000.0 * std::f64::consts::TAU;
            let sample = (angle.sin() * LOUDNESS).round() as i16;
            wav.extend(sample.to_le_bytes());
            wav.extend(sample.to_le_bytes());
        }
        std::fs::write(&path, wav).unwrap();
        Self(path)
    }
}

impl Drop for Tone {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct Session {
    input: Sender<Input>,
    notices: Receiver<String>,
    result: JoinHandle<Result<usize, Error>>,
}

impl Session {
    fn start(file: &Tone, sink: Option<String>) -> Self {
        let (input, inputs) = channel();
        let (sender, notices) = channel();
        let notify = move |notice: Notice<'_>| {
            let text = match notice {
                Notice::Playing(at) => format!("playing {}", at.as_secs()),
                Notice::Paused(at) => format!("paused {}", at.as_secs()),
                Notice::Status {
                    position, sound, ..
                } => format!("status {} {}", position.as_secs(), sound.len()),
                _ => return,
            };
            let _ = sender.send(text);
        };
        let place = Place::Computer {
            service: service().unwrap(),
            sink,
        };
        let plan = Plan::new(vec![file.0.clone()]);
        let player = Player::new(plan, place, Timing::default(), notify).unwrap();
        Self {
            input,
            notices,
            result: thread::spawn(move || player.run(&inputs)),
        }
    }

    #[track_caller]
    fn expect(&self, expected: &str) -> String {
        let notice = self.notices.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(notice.starts_with(expected), "{notice}, not {expected}");
        notice
    }

    fn quit(self) {
        let _ = self.input.send(Input::Quit);
        self.result.join().unwrap().unwrap();
    }
}

fn loudest(frames: &[Frame]) -> f32 {
    frames
        .iter()
        .map(|frame| frame.left.abs().max(frame.right.abs()))
        .fold(0.0, f32::max)
}

/// The loudest sample of a short while.
fn peak_of(mut client: AudioClient) -> f32 {
    let format = WaveFormat::new(32, 32, SampleType::Float, 48_000, 2, None);
    let mode = StreamMode::PollingShared {
        autoconvert: true,
        buffer_duration_hns: 5_000_000,
    };
    client
        .initialize_client(&format, Direction::Capture, mode, None)
        .unwrap();
    let packets = client.get_audiocaptureclient().unwrap();
    client.start_stream().unwrap();
    // What was on its way before is not meant.
    let mut bytes = std::collections::VecDeque::new();
    for _ in 0..2 {
        bytes.clear();
        thread::sleep(Duration::from_millis(150));
        while let Some(1..) = packets.get_next_packet_size().unwrap() {
            packets.read_from_device_to_deque(&mut bytes).unwrap();
        }
    }
    let (samples, _) = bytes.make_contiguous().as_chunks();
    let loud = samples
        .iter()
        .map(|sample| f32::from_le_bytes(*sample).abs());
    loud.fold(0.0, f32::max)
}

/// What one output plays.
fn peak(id: &str) -> f32 {
    let output = DeviceEnumerator::new().unwrap().get_device(id).unwrap();
    peak_of(output.get_iaudioclient().unwrap())
}

/// What one process plays.
fn peak_from(process: u32) -> f32 {
    peak_of(
        AudioClient::new_application_loopback_client(process, true)
            .join()
            .unwrap(),
    )
}

/// What a recording for a speaker hears.
fn recorded() -> f32 {
    let mut recording = Loopback::open(Passer::current(), rate()).unwrap();
    let mut frames = Vec::new();
    // What was on its way before is not meant.
    thread::sleep(Duration::from_millis(150));
    recording.read(&mut frames).unwrap();
    frames.clear();
    thread::sleep(Duration::from_millis(150));
    recording.read(&mut frames).unwrap();
    loudest(&frames)
}

fn current() -> String {
    Endpoint::current().unwrap().id().unwrap()
}

fn is_muted(id: &str) -> bool {
    Endpoint::find(id).unwrap().is_muted().unwrap()
}

#[test]
#[ignore = "needs an output"]
fn a_file_plays_at_the_right_speed_and_can_pause() {
    let _alone = alone();
    let outputs = sinks(&service().unwrap()).unwrap();
    println!("{outputs:#?}");
    assert_eq!(outputs.iter().filter(|sink| sink.is_default).count(), 1);
    let file = Tone::new("speed", 5);
    for sink in [None, Some(current())] {
        let start = Instant::now();
        let session = Session::start(&file, sink);
        session.expect("playing 0");
        println!("playing after {:?}", start.elapsed());
        thread::sleep(Duration::from_millis(1500));
        session.input.send(Input::Status).unwrap();
        let status = session.expect("status 1");
        assert!(status.ends_with(" 2048"), "{status}");
        session.input.send(Input::PauseOrResume).unwrap();
        session.expect("paused 1");
        thread::sleep(Duration::from_millis(700));
        session.input.send(Input::PauseOrResume).unwrap();
        session.expect("playing 1");
        session.result.join().unwrap().unwrap();
        let time = start.elapsed();
        println!("5 s with a pause of 0.7 s took {time:?}");
        assert!((5.5..6.8).contains(&time.as_secs_f64()), "{time:?}");
    }
}

#[test]
#[ignore = "needs an output"]
fn a_muted_computer_is_still_recorded() {
    let _alone = alone();
    let before = AsBefore::now();
    let file = Tone::new("muted", 20);
    let session = Session::start(&file, None);
    session.expect("playing");
    let capacity = NonZeroUsize::new(480_000).unwrap();
    let (capture, mut reader) = Capture::start(&service().unwrap(), rate(), capacity).unwrap();
    println!("recording {}", capture.output());
    for muted in [false, true, false] {
        before.set_muted(muted);
        thread::sleep(Duration::from_millis(200));
        let _ = reader.skip(usize::MAX);
        thread::sleep(Duration::from_millis(500));
        let mut frames = vec![Frame::SILENCE; reader.queued()];
        let count = reader.read(&mut frames);
        let peak = loudest(&frames);
        println!("muted: {muted}, {count} frames in 0.5 s, loudest {peak}");
        assert!((22_000..27_000).contains(&count) && peak > AUDIBLE);
    }
    assert!(capture.failure().is_none() && capture.dropped() == 0);
    session.quit();
}

#[test]
#[ignore = "needs an output"]
fn the_volume_changes_and_turning_it_up_ends_a_mute() {
    let _alone = alone();
    let before = AsBefore::now();
    let service = service().unwrap();
    let id = current();
    let output = Endpoint::find(&id).unwrap();
    // Nothing plays, and a low volume is no harm in any case.
    output.set_volume(0.1).unwrap();
    output.set_muted(true).unwrap();
    let down = change_volume(&service, None, -5).unwrap();
    assert!((down.percent, down.muted) == (5, true));
    let up = change_volume(&service, Some(&id), 10).unwrap();
    assert!((up.percent, up.muted) == (15, false));
    assert_eq!(change_volume(&service, None, 0).unwrap(), up);
    drop(before);
}

/// The sound of other programs goes where the detour leads it, and every way for the
/// holder to end gives the computer its sound back.
#[test]
#[ignore = "needs an output, and a second one for a part of it"]
fn the_detour_leads_the_sound_and_leaves_no_trace() {
    let _alone = alone();
    let before = AsBefore::now();
    let id = current();
    let mut other = before.0.iter().map(|(other, ..)| other.clone());
    let other = other.rfind(|other| *other != id);
    before.set_muted(false);
    let program = Path::new(PROGRAM);
    let file = Tone::new("detour", 60);
    let session = Session::start(&file, None);
    session.expect("playing");
    {
        let mut detour = Detour::start(program).unwrap();
        assert!(!is_muted(&id));
        detour.keep().unwrap();
        assert!(is_muted(&id) && recorded() > AUDIBLE);
        // While one is at work, its mute is not taken for a leftover.
        assert!(!recover().unwrap() && is_muted(&id));
        assert_eq!(detour.pass_to(None).unwrap(), id);
        assert!(!is_muted(&id));
        assert_eq!(detour.pass_to(Some("unplugged")).unwrap(), id);
        assert!(!is_muted(&id));
        match &other {
            Some(other) => {
                let helper = Passer::current().unwrap();
                Endpoint::find(other).unwrap().set_volume(LOW).unwrap();
                assert!(peak(other) < FAINT, "something else plays there");
                assert_eq!(detour.pass_to(Some(other)).unwrap(), *other);
                assert!(is_muted(&id) && !is_muted(other));
                let (passed, there) = (peak_from(helper), peak(other));
                println!("passed on: {passed}, recorded from the other output: {there}");
                assert!(passed > AUDIBLE && there > FAINT && recorded() > AUDIBLE);
                detour.keep().unwrap();
                assert!(peak(other) < FAINT && peak_from(helper) < FAINT && is_muted(&id));
            }
            None => println!("NOT RUN: there is no second output"),
        }
    }
    assert!(
        !is_muted(&id) && Passer::current().is_none(),
        "after the end"
    );

    // A mute of the user is left alone.
    Endpoint::find(&id).unwrap().set_muted(true).unwrap();
    {
        let mut detour = Detour::start(program).unwrap();
        detour.keep().unwrap();
        detour.pass_to(None).unwrap();
        assert!(is_muted(&id));
    }
    assert!(is_muted(&id));
    before.set_muted(false);

    // A holder that is killed cannot clean up. The next start does.
    let mut holder = Command::new(program)
        .arg("hold-output")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(holder.stdin.as_mut().unwrap(), b"away\n").unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while !is_muted(&id) {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(20));
    }
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert!(is_muted(&id), "nothing can clean up after that");
    assert!(recover().unwrap() && !is_muted(&id));
    assert!(!recover().unwrap());
    session.quit();
}

#[test]
#[ignore = "needs an output"]
fn a_speaker_receives_what_the_computer_plays() {
    let _alone = alone();
    let speaker = Mock::start(Behaviour::Music, |_| String::new());
    let file = Tone::new("speaker", 30);
    let session = Session::start(&file, None);
    session.expect("playing");
    let (input, inputs) = channel();
    let (sender, notices) = channel();
    let target = Target {
        coordinator: speaker.address,
        port: 0,
        rate: rate(),
        buffer: Duration::from_millis(200),
        timing: Timing::default(),
    };
    let stream = thread::spawn(move || {
        stream_system(&service().unwrap(), target, &inputs, |notice| {
            let _ = sender.send(format!("{notice:?}"));
        })
    });
    let until = Instant::now() + Duration::from_secs(12);
    while !notices
        .recv_timeout(until - Instant::now())
        .unwrap()
        .starts_with("Playing")
    {}
    thread::sleep(Duration::from_secs(3));
    input.send(system_stream::Input::Quit).unwrap();
    stream.join().unwrap().unwrap();
    session.quit();

    let stream = speaker.state.lock().unwrap().streams[0].clone();
    let left: Vec<i16> = stream[44..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|frame| i16::from_le_bytes([frame[0], frame[1]]))
        .collect();
    let first = left.iter().position(|sample| sample.abs() > 20).unwrap();
    // A tone never rests, so a gap would show as silence. At 440 Hz, 48 samples hold
    // nearly half a wave.
    let heard = &left[first + 4800..left.len() - 4800];
    let quiet = heard
        .chunks(120)
        .filter(|part| part.iter().all(|sample| sample.abs() < 20))
        .count();
    println!("{} samples with sound, {quiet} gaps", heard.len());
    assert!(heard.len() > 96_000 && quiet == 0);
}
