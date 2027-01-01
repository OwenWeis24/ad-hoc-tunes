//! The sound of a real Mac. The tests are ignored by default: they need an output, and
//! the permission to record system audio for the terminal. What they play is nearly
//! silent, and they leave every output as it was.
#![cfg(target_os = "macos")]

mod mock;

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ad_hoc_tunes::audio::Frame;
use ad_hoc_tunes::capture::Capture;
use ad_hoc_tunes::cast::Timing;
use ad_hoc_tunes::detour::{Detour, recover};
use ad_hoc_tunes::domain::SampleRate;
use ad_hoc_tunes::macaudio::{Endpoint, Loopback, Passer};
use ad_hoc_tunes::output::{change_volume, service, sinks};
use ad_hoc_tunes::player::{Error, Input, Notice, Place, Plan, Player};
use ad_hoc_tunes::stream::wav_header;
use ad_hoc_tunes::system_stream::{self, Target, stream_system};
use coreaudio::{
    AppTapAggregateDevice, AudioObject, DEVICE_IS_RUNNING_SOMEWHERE, DEVICE_UID,
    DeviceAggregateDevice, MissingQualifier, Process, ProcessTap, SYSTEM_DEFAULT_OUTPUT,
    SYSTEM_TRANSLATE_PID_TO_PROCESS, SYSTEM_TRANSLATE_UID_TO_DEVICE, Scope, System, TapMute,
};
use mock::{Behaviour, Mock};

const PROGRAM: &str = env!("CARGO_BIN_EXE_ad-hoc-tunes");
/// About -44 dB.
const LOUDNESS: f64 = 200.0;
/// Less than that by far, and more than any rounding.
const AUDIBLE: f32 = 0.001;

/// They all use the default output. One that failed does not stop the others.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn rate() -> SampleRate {
    SampleRate::new(48_000).unwrap()
}

/// Puts the default output and its volume back.
struct AsBefore {
    id: String,
    volume: Option<f32>,
    muted: bool,
}

impl AsBefore {
    fn now() -> Self {
        let output = Endpoint::current().unwrap();
        Self {
            id: output.id().unwrap(),
            volume: output.volume().ok(),
            muted: output.is_muted().unwrap(),
        }
    }
}

impl Drop for AsBefore {
    fn drop(&mut self) {
        make_default(&self.id);
        let output = Endpoint::find(&self.id).unwrap();
        if let Some(volume) = self.volume {
            output.set_volume(volume).unwrap();
            output.set_muted(self.muted).unwrap();
        }
    }
}

fn system() -> AudioObject<System> {
    AudioObject::default()
}

fn device(id: &str) -> u32 {
    let wanted = SYSTEM_TRANSLATE_UID_TO_DEVICE.with_qualifier(id.to_owned());
    system().get_property(wanted).unwrap()
}

fn make_default(id: &str) {
    system()
        .set_property(SYSTEM_DEFAULT_OUTPUT, device(id))
        .unwrap();
}

fn process(number: u32) -> AudioObject<Process> {
    let number = i32::try_from(number).unwrap();
    let wanted = SYSTEM_TRANSLATE_PID_TO_PROCESS.with_qualifier(number);
    let id = system().get_property(wanted).unwrap();
    assert!(id != 0, "macOS does not know process {number}");
    AudioObject::from(id)
}

/// A file with a quiet tone that is removed again.
struct Tone(PathBuf);

impl Tone {
    fn new(name: &str, seconds: u32) -> Self {
        let name = format!("tunes-mac-{}-{name}.wav", std::process::id());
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
    result: Option<JoinHandle<Result<usize, Error>>>,
}

/// A test that failed must not play on into the next one.
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.input.send(Input::Quit);
        if let Some(result) = self.result.take() {
            let _ = result.join();
        }
    }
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
            result: Some(thread::spawn(move || player.run(&inputs))),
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
        self.finish();
    }

    /// Waits for the end of the file.
    fn finish(mut self) {
        self.result.take().unwrap().join().unwrap().unwrap();
    }
}

fn loudest(frames: &[Frame]) -> f32 {
    frames
        .iter()
        .map(|frame| frame.left.abs().max(frame.right.abs()))
        .fold(0.0, f32::max)
}

/// What one process plays.
fn peak_from(number: u32) -> f32 {
    let process = process(number);
    let tap = ProcessTap::stereo_mixdown(&[process], "test", TapMute::Unmuted).unwrap();
    let id = format!("test-{}", std::process::id());
    let holder = AppTapAggregateDevice::with_tap("test", &id, tap.uid()).unwrap();
    let peak = Arc::new(AtomicU32::new(0));
    let loudest = Arc::clone(&peak);
    let mut calls = holder
        .device()
        .add_io_proc(Scope::Input, move |buffers| {
            for sample in buffers.iter().flat_map(|buffer| buffer.data.iter()) {
                // Positive floats have the order of their bits.
                loudest.fetch_max(sample.abs().to_bits(), Ordering::Relaxed);
            }
        })
        .unwrap();
    calls.play().unwrap();
    // What was on its way before is not meant.
    thread::sleep(Duration::from_millis(300));
    peak.store(0, Ordering::Relaxed);
    thread::sleep(Duration::from_millis(300));
    f32::from_bits(peak.load(Ordering::Relaxed))
}

/// What a recording for a speaker hears.
fn recorded() -> f32 {
    let mut recording = Loopback::open(Passer::current(), rate()).unwrap();
    let mut frames = Vec::new();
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

/// A second output, which plays on the first one. Every Mac can make one, and it has no
/// input, so macOS does not ask for the microphone.
struct Second {
    id: String,
    device: DeviceAggregateDevice,
}

impl Second {
    fn new() -> Self {
        let first = AudioObject::from(device(&current()));
        let device = DeviceAggregateDevice::new("ad-hoc-tunes test", vec![first], false).unwrap();
        // Other programs learn of it a moment later.
        thread::sleep(Duration::from_millis(500));
        let id = device.device().get_property(DEVICE_UID).unwrap();
        Self { id, device }
    }

    /// Whether any program plays on it. Asked of a program, macOS would only name the
    /// first output, which is behind this one.
    fn is_used(&self) -> bool {
        let device = self.device.device();
        device.get_property(DEVICE_IS_RUNNING_SOMEWHERE).unwrap()
    }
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
        session.finish();
        let time = start.elapsed();
        println!("5 s with a pause of 0.7 s took {time:?}");
        assert!((5.5..6.8).contains(&time.as_secs_f64()), "{time:?}");
    }
}

#[test]
#[ignore = "needs an output and the permission to record"]
fn the_recording_is_exact_at_every_volume_and_rate() {
    let _alone = alone();
    let before = AsBefore::now();
    let output = Endpoint::current().unwrap();
    let file = Tone::new("exact", 30);
    let session = Session::start(&file, None);
    session.expect("playing");
    for (hz, volume, muted) in [
        (48_000_u32, 0.3, false),
        (48_000, 0.0, true),
        (44_100, 0.3, false),
    ] {
        output.set_volume(volume).unwrap();
        output.set_muted(muted).unwrap();
        let rate = SampleRate::new(hz).unwrap();
        let capacity = NonZeroUsize::new(480_000).unwrap();
        let (capture, mut reader) = Capture::start(&service().unwrap(), rate, capacity).unwrap();
        thread::sleep(Duration::from_millis(500));
        let _ = reader.skip(usize::MAX);
        thread::sleep(Duration::from_secs(2));
        let mut frames = vec![Frame::SILENCE; reader.queued()];
        let count = reader.read(&mut frames);
        let peak = loudest(&frames);
        let waves = frames
            .windows(2)
            .filter(|pair| pair[0].left < 0.0 && pair[1].left >= 0.0)
            .count();
        let pitch = waves as f64 * f64::from(hz) / count as f64;
        println!("{hz} Hz, muted: {muted}, {count} frames, loudest {peak}, {pitch:.1} Hz");
        assert!((1.9..2.15).contains(&(count as f64 / f64::from(hz))));
        assert!((f64::from(peak) - LOUDNESS / 32_768.0).abs() < 0.000_2);
        assert!((pitch - 440.0).abs() < 2.0);
        assert!(capture.failure().is_none() && capture.dropped() == 0);
    }
    drop(before);
    session.quit();
}

#[test]
#[ignore = "needs an output with a volume"]
fn the_volume_changes_and_turning_it_up_ends_a_mute() {
    let _alone = alone();
    let before = AsBefore::now();
    let service = service().unwrap();
    let id = current();
    let output = Endpoint::find(&id).unwrap();
    output.set_volume(0.1).unwrap();
    output.set_muted(true).unwrap();
    // The steps of the hardware are not always whole percents.
    let is_near = |percent: u8, wanted: u8| percent.abs_diff(wanted) <= 2;
    let down = change_volume(&service, None, -5).unwrap();
    assert!(is_near(down.percent, 5) && down.muted, "{down:?}");
    let up = change_volume(&service, Some(&id), 10).unwrap();
    assert!(is_near(up.percent, 15) && !up.muted, "{up:?}");
    let now = change_volume(&service, None, 0).unwrap();
    assert!(is_near(now.percent, up.percent) && !now.muted, "{now:?}");
    drop(before);
}

/// Playing and recording go on when the user picks another output.
#[test]
#[ignore = "needs an output and the permission to record"]
fn playing_and_recording_follow_the_default_output() {
    let _alone = alone();
    let second = Second::new();
    let before = AsBefore::now();
    let file = Tone::new("follow", 30);
    let session = Session::start(&file, None);
    session.expect("playing");
    assert!(!second.is_used());
    let capacity = NonZeroUsize::new(480_000).unwrap();
    let (capture, mut reader) = Capture::start(&service().unwrap(), rate(), capacity).unwrap();
    for id in [&second.id, &before.id] {
        make_default(id);
        thread::sleep(Duration::from_millis(1500));
        let _ = reader.skip(usize::MAX);
        thread::sleep(Duration::from_secs(1));
        let mut frames = vec![Frame::SILENCE; reader.queued()];
        let count = reader.read(&mut frames);
        let (peak, name) = (loudest(&frames), capture.output());
        println!("on {name}: {count} frames, loudest {peak}");
        assert_eq!(name, Endpoint::find(id).unwrap().name().unwrap());
        assert!((44_000..52_000).contains(&count) && peak > AUDIBLE);
        assert_eq!(second.is_used(), *id == second.id);
    }
    assert!(capture.failure().is_none());
    session.quit();
}

/// The sound of other programs goes where the detour leads it, and every way for the
/// holder to end gives the computer its sound back. Whether the other outputs are
/// silent meanwhile is for an ear to say: no recording shows it.
#[test]
#[ignore = "needs an output and the permission to record"]
fn the_detour_leads_the_sound_and_leaves_no_trace() {
    let _alone = alone();
    let second = Second::new();
    let id = current();
    let program = Path::new(PROGRAM);
    let file = Tone::new("detour", 60);
    let session = Session::start(&file, None);
    session.expect("playing");
    {
        let mut detour = Detour::start(program).unwrap();
        let helper = Passer::current().unwrap();
        detour.keep().unwrap();
        assert!(recorded() > AUDIBLE && !recover().unwrap());
        assert!(peak_from(helper) == 0.0);
        assert_eq!(detour.pass_to(None).unwrap(), id);
        assert_eq!(detour.pass_to(Some("unplugged")).unwrap(), id);
        assert!(recorded() > AUDIBLE);
        let other = second.id.clone();
        assert_eq!(detour.pass_to(Some(&other)).unwrap(), other);
        let peak = peak_from(helper);
        println!("passed on: {peak}");
        assert!(peak > AUDIBLE && second.is_used());
        // Once, and not a second time through the helper.
        let once = recorded();
        assert!((f64::from(once) - LOUDNESS / 32_768.0).abs() < 0.000_2);
        detour.keep().unwrap();
        assert!(peak_from(helper) == 0.0 && recorded() > AUDIBLE);
        assert!(!second.is_used());
    }
    assert!(Passer::current().is_none(), "after the end");

    let mut holder = Command::new(program)
        .arg("hold-output")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(holder.stdin.as_mut().unwrap(), b"away\n").unwrap();
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(Passer::current(), Some(holder.id()));
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert!(Passer::current().is_none() && recorded() > AUDIBLE);
    drop(Detour::start(program).unwrap());
    session.quit();
}

#[test]
#[ignore = "needs an output and the permission to record"]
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
