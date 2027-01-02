//! The whole path from a sound service to a speaker. The first tests simulate
//! both. The ignored ones record from a real PipeWire or PulseAudio. For Windows and
//! macOS see `tests/windows.rs` and `tests/macos.rs`.
#![cfg(all(unix, not(target_os = "macos")))]

mod mock;

use std::io::{BufReader, Write};
use std::num::NonZeroUsize;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ad_hoc_tunes::audio::Frame;
use ad_hoc_tunes::capture::{Capture, service};
use ad_hoc_tunes::cast::{Failure, Timing};
use ad_hoc_tunes::domain::SampleRate;
use ad_hoc_tunes::stream::{LiveSource, wav_header};
use ad_hoc_tunes::system_stream::{Error, Input, Notice, Target, stream_system};
use mock::{Behaviour, Mock};
use pulseaudio::protocol::{self, Command as Pulse};

const HZ: u32 = 48_000;

fn rate() -> SampleRate {
    SampleRate::new(HZ).unwrap()
}

/// Every frame differs from its neighbours, so that a lost one shows.
fn sound(number: u32) -> i16 {
    (number % 30_000 + 1) as i16
}

/// The parts of the PulseAudio protocol that a recording needs.
struct Service {
    path: PathBuf,
    state: Arc<Mutex<ServiceState>>,
}

struct ServiceState {
    output: &'static std::ffi::CStr,
    /// Whether it still accepts connections.
    running: bool,
    clients: Vec<UnixStream>,
}

impl Service {
    fn start() -> Self {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("tunes-{}-{number}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let state = Arc::new(Mutex::new(ServiceState {
            output: c"speakers",
            running: true,
            clients: Vec::new(),
        }));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for client in listener.incoming() {
                let client = client.unwrap();
                let mut state = shared.lock().unwrap();
                if state.running {
                    state.clients.push(client.try_clone().unwrap());
                    let shared = Arc::clone(&shared);
                    thread::spawn(move || serve(client, &shared));
                }
            }
        });
        Self { path, state }
    }

    fn change_output(&self, output: &'static std::ffi::CStr) {
        let mut state = self.state.lock().unwrap();
        state.output = output;
        let event = Pulse::SubscribeEvent(protocol::SubscriptionEvent {
            event_facility: protocol::SubscriptionEventFacility::Server,
            event_type: protocol::SubscriptionEventType::Changed,
            index: None,
        });
        for client in &mut state.clients {
            let _ =
                protocol::write_command_message(client, u32::MAX, &event, protocol::MAX_VERSION);
        }
    }

    fn set_running(&self, running: bool) {
        let mut state = self.state.lock().unwrap();
        state.running = running;
        if !running {
            for client in state.clients.drain(..) {
                let _ = client.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn serve(client: UnixStream, state: &Arc<Mutex<ServiceState>>) {
    const V: u16 = protocol::MAX_VERSION;
    let mut input = BufReader::new(client.try_clone().unwrap());
    while let Ok((number, command)) = protocol::read_command_message(&mut input, V) {
        let locked = state.lock().unwrap();
        let mut out = &client;
        match command {
            Pulse::Auth(_) => {
                let reply = protocol::AuthReply {
                    version: V,
                    ..Default::default()
                };
                protocol::write_reply_message(&mut out, number, &reply, V).unwrap();
            }
            Pulse::SetClientName(_) => {
                let reply = protocol::SetClientNameReply { client_id: 1 };
                protocol::write_reply_message(&mut out, number, &reply, V).unwrap();
            }
            Pulse::Subscribe(_) => protocol::write_ack_message(&mut out, number).unwrap(),
            Pulse::GetServerInfo => {
                let reply = protocol::ServerInfo {
                    default_sink_name: Some(locked.output.to_owned()),
                    ..Default::default()
                };
                protocol::write_reply_message(&mut out, number, &reply, V).unwrap();
            }
            Pulse::CreateRecordStream(wanted) => {
                assert_eq!(wanted.source_name.as_deref(), Some(c"@DEFAULT_MONITOR@"));
                assert_eq!(wanted.sample_spec.sample_rate, HZ);
                let reply = protocol::CreateRecordStreamReply {
                    channel: 3,
                    sample_spec: wanted.sample_spec,
                    channel_map: wanted.channel_map,
                    ..Default::default()
                };
                protocol::write_reply_message(&mut out, number, &reply, V).unwrap();
                let (client, state) = (client.try_clone().unwrap(), Arc::clone(state));
                thread::spawn(move || play_forever(client, &state));
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

/// Delivers 20 ms at a time, in real time, until the client leaves.
fn play_forever(mut client: UnixStream, state: &Mutex<ServiceState>) {
    let start = Instant::now();
    let mut sent = 0;
    loop {
        thread::sleep(Duration::from_millis(5));
        while f64::from(sent) < start.elapsed().as_secs_f64() * f64::from(HZ) {
            let mut bytes = Vec::new();
            for number in sent..sent + 960 {
                let sample = f32::from(sound(number)) / 32_768.0;
                bytes.extend(sample.to_le_bytes());
                bytes.extend((-sample).to_le_bytes());
            }
            sent += 960;
            let head = protocol::Descriptor {
                length: bytes.len() as u32,
                channel: 3,
                offset: 0,
                flags: protocol::DescriptorFlags::empty(),
            };
            let _whole_messages = state.lock().unwrap();
            if protocol::write_descriptor(&mut client, &head).is_err()
                || client.write_all(&bytes).is_err()
            {
                return;
            }
        }
    }
}

/// Runs the stream and collects its notices as text.
struct Running {
    input: Sender<Input>,
    notices: Receiver<String>,
    delays: Receiver<Duration>,
    result: thread::JoinHandle<Result<(), Error>>,
}

fn run(path: &PathBuf, speaker: &Mock) -> Running {
    let (input, commands) = channel();
    let (sender, notices) = channel();
    let (delays, told) = channel();
    let target = Target {
        coordinator: speaker.address,
        port: 0,
        rate: rate(),
        buffer: Duration::from_millis(100),
        timing: Timing {
            poll: Duration::from_millis(50),
            start: Duration::from_secs(2),
            grace: Duration::from_secs(2),
        },
    };
    let path = path.to_owned();
    let result = thread::spawn(move || {
        stream_system(&path, target, &commands, |notice| {
            let text = match notice {
                // Comes at any time; it has a test of its own.
                Notice::Delay(delay) => {
                    let _ = delays.send(delay);
                    return;
                }
                Notice::Output(name) => format!("output {name}"),
                Notice::Playing => "playing".into(),
                Notice::Paused => "paused".into(),
                Notice::Stopped(failure) => format!("stopped: {failure}"),
                Notice::Status(status) => {
                    format!("status {} {}", status.streaming, status.heard)
                }
            };
            let _ = sender.send(text);
        })
    });
    Running {
        input,
        notices,
        delays: told,
        result,
    }
}

impl Running {
    #[track_caller]
    fn expect(&self, notice: &str) {
        let got = self.notices.recv_timeout(Duration::from_secs(12)).unwrap();
        assert!(got.starts_with(notice), "{got:?} instead of {notice:?}");
    }

    fn quit(self) {
        self.input.send(Input::Quit).unwrap();
        self.result.join().unwrap().unwrap();
        assert_eq!(self.notices.try_iter().collect::<Vec<_>>(), [""; 0]);
    }
}

fn speaker(behaviour: Behaviour) -> Mock {
    Mock::start(behaviour, |_| String::new())
}

/// The left samples of a received stream, after checking all of its framing.
fn samples(stream: &[u8]) -> Vec<i16> {
    let header = wav_header(rate(), ad_hoc_tunes::stream::longest_wav()).unwrap();
    assert_eq!(stream[..44], header);
    stream[44..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|frame| {
            let left = i16::from_le_bytes([frame[0], frame[1]]);
            assert_eq!(i16::from_le_bytes([frame[2], frame[3]]), -left);
            left
        })
        .collect()
}

/// Checks that audio starts after the buffer's silence and then has no gap.
fn assert_unbroken(stream: &[u8]) {
    let samples = samples(stream);
    let first = samples.iter().position(|sample| *sample != 0).unwrap();
    assert!(first >= 4800, "{first}");
    assert!(samples.len() - first > 9600, "too short to tell");
    for pair in samples[first..].windows(2) {
        assert_eq!(i32::from(pair[1]), i32::from(pair[0]) % 30_000 + 1);
    }
}

#[test]
fn the_speaker_receives_what_the_computer_plays() {
    let (service, speaker) = (Service::start(), speaker(Behaviour::Music));
    let running = run(&service.path, &speaker);
    running.expect("output speakers");
    running.expect("playing");
    thread::sleep(Duration::from_millis(500));
    running.input.send(Input::Status).unwrap();
    running.expect("status true true");
    running.quit();
    assert_unbroken(&speaker.state.lock().unwrap().streams[0]);
    assert_eq!(speaker.actions(), ["SetAVTransportURI", "Play", "Stop"]);
}

#[test]
fn the_delay_of_the_speaker_is_measured() {
    let (service, speaker) = (Service::start(), speaker(Behaviour::Punctual));
    let running = run(&service.path, &speaker);
    let delay = running
        .delays
        .recv_timeout(Duration::from_secs(12))
        .unwrap();
    // The speaker waits before it plays the first byte, and the first sound comes
    // after the silence at the start.
    let truth = mock::PUNCTUAL_DELAY + Duration::from_millis(100);
    assert!(
        delay.abs_diff(truth) < Duration::from_millis(120),
        "{delay:?}"
    );
    running.input.send(Input::Quit).unwrap();
    running.result.join().unwrap().unwrap();
}

#[test]
fn a_speaker_that_falls_behind_while_playing_is_measured_again() {
    let (service, speaker) = (Service::start(), speaker(Behaviour::Punctual));
    let running = run(&service.path, &speaker);
    let limit = Duration::from_secs(12);
    let before = running.delays.recv_timeout(limit).unwrap();
    let more = Duration::from_millis(400);
    {
        let mut state = speaker.state.lock().unwrap();
        state.began = state.began.map(|began| began + more);
    }
    let changed = Instant::now();
    loop {
        let left = limit.saturating_sub(changed.elapsed());
        let delay = running.delays.recv_timeout(left).unwrap();
        if delay.abs_diff(before + more) < Duration::from_millis(120) {
            break;
        }
    }
    running.input.send(Input::Quit).unwrap();
    running.result.join().unwrap().unwrap();
}

#[test]
fn a_speaker_that_stops_telling_its_position_is_still_watched() {
    let (service, speaker) = (Service::start(), speaker(Behaviour::Punctual));
    let running = run(&service.path, &speaker);
    running.expect("output");
    running.expect("playing");
    // The delay is being measured now.
    thread::sleep(Duration::from_millis(300));
    speaker.state.lock().unwrap().hides_position = true;
    thread::sleep(Duration::from_millis(1500));
    speaker.state.lock().unwrap().transport = "STOPPED";
    running.expect("stopped");
    running.quit();
}

#[test]
fn pausing_here_or_in_the_app_always_resumes_live() {
    let (service, speaker) = (Service::start(), speaker(Behaviour::Music));
    let running = run(&service.path, &speaker);
    running.expect("output");
    running.expect("playing");
    running.input.send(Input::PauseOrResume).unwrap();
    running.expect("paused");
    thread::sleep(Duration::from_millis(1000));
    assert_eq!(speaker.state.lock().unwrap().transport, "STOPPED");
    running.input.send(Input::PauseOrResume).unwrap();
    running.expect("playing");

    speaker.state.lock().unwrap().transport = "PAUSED_PLAYBACK";
    running.expect("paused");
    speaker.state.lock().unwrap().transport = "PLAYING";
    running.expect("playing");
    thread::sleep(Duration::from_millis(500));

    speaker.state.lock().unwrap().transport = "STOPPED";
    running.expect("stopped");
    running.input.send(Input::PauseOrResume).unwrap();
    running.expect("playing");
    thread::sleep(Duration::from_millis(500));
    running.quit();
    let state = speaker.state.lock().unwrap();
    assert_eq!(state.streams.len(), 4);
    assert_unbroken(&state.streams[2]);
    assert_unbroken(&state.streams[3]);
}

#[test]
fn follows_the_default_output_and_survives_a_restart_of_the_service() {
    let (service, speaker) = (Service::start(), speaker(Behaviour::Music));
    let running = run(&service.path, &speaker);
    running.expect("output speakers");
    running.expect("playing");
    service.change_output(c"headphones");
    running.expect("output headphones");
    service.set_running(false);
    thread::sleep(Duration::from_millis(700));
    service.set_running(true);
    thread::sleep(Duration::from_millis(800));
    running.quit();

    let state = speaker.state.lock().unwrap();
    assert_eq!(state.streams.len(), 1, "the speaker noticed nothing");
    let samples = samples(&state.streams[0]);
    assert_ne!(samples.last(), Some(&0), "the sound came back");
}

#[test]
fn ends_when_the_service_is_gone_or_something_else_plays() {
    let gone = run(&"/nonexistent".into(), &speaker(Behaviour::Music));
    assert!(matches!(
        gone.result.join().unwrap(),
        Err(Error::Capture(_))
    ));

    let (service, speaker) = (Service::start(), speaker(Behaviour::Music));
    let running = run(&service.path, &speaker);
    running.expect("output");
    running.expect("playing");
    speaker.state.lock().unwrap().uri = "x-sonos-spotify:other".into();
    assert!(matches!(
        running.result.join().unwrap(),
        Err(Error::Speaker(Failure::Replaced))
    ));
    assert_eq!(speaker.actions(), ["SetAVTransportURI", "Play"]);

    let speaker = self::speaker(Behaviour::Music);
    let running = run(&service.path, &speaker);
    running.expect("output");
    running.expect("playing");
    service.set_running(false);
    assert!(matches!(
        running.result.join().unwrap(),
        Err(Error::Capture(_))
    ));
}

#[test]
fn a_speaker_that_never_plays_is_an_error() {
    let service = Service::start();
    let running = run(&service.path, &speaker(Behaviour::NeverFetches));
    assert!(matches!(
        running.result.join().unwrap(),
        Err(Error::Speaker(Failure::NeverFetched { .. }))
    ));
}

/// Processor time used by this process so far. Linux counts it in hundredths.
fn cpu_time() -> Duration {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<&str> = stat.rsplit(')').next().unwrap().split(' ').collect();
    let ticks: u64 = fields[12].parse::<u64>().unwrap() + fields[13].parse::<u64>().unwrap();
    Duration::from_millis(ticks * 10)
}

/// Records and encodes with nothing playing, and prints what that costs.
fn measure_idle() {
    let buffer = Duration::from_millis(500);
    let ring = NonZeroUsize::new(LiveSource::ring_frames(rate(), buffer)).unwrap();
    let (capture, reader) = Capture::start(&service().unwrap(), rate(), ring).unwrap();
    let source = Arc::new(LiveSource::new(reader, rate(), buffer));
    let before = cpu_time();
    let writing = Arc::clone(&source);
    thread::spawn(move || writing.write(&mut std::io::sink()));
    let time = Duration::from_secs(10);
    thread::sleep(time);
    println!(
        "{:?} of processor time in {time:?}, {:?} padded, {:?} late, {} dropped",
        cpu_time() - before,
        source.padded(),
        source.late(),
        capture.dropped()
    );
}

fn pactl(arguments: &[&str]) {
    let status = Command::new("pactl").args(arguments).status().unwrap();
    assert!(status.success(), "pactl {arguments:?}");
}

/// Plays a second of `sound` through the real service and returns what was recorded.
fn record_playback(file: &Path) -> Vec<i16> {
    let capacity = NonZeroUsize::new(HZ as usize * 10).unwrap();
    let (capture, mut reader) = Capture::start(&service().unwrap(), rate(), capacity).unwrap();
    println!("recording {}", capture.output());
    assert!(Command::new("paplay").arg(file).status().unwrap().success());
    thread::sleep(Duration::from_millis(500));
    assert!(capture.failure().is_none());
    assert_eq!(capture.dropped(), 0);
    let mut frames = vec![Frame::SILENCE; reader.queued()];
    let read = reader.read(&mut frames);
    assert_eq!(read, frames.len());
    println!("{read} frames");
    frames
        .iter()
        .map(|frame| (frame.left * 32_768.0).round() as i16)
        .collect()
}

/// Needs a running service, `pactl` and `paplay`. It adds outputs without hardware
/// and removes nothing, so it is meant for throwaway machines.
#[test]
#[ignore = "needs a real PipeWire or PulseAudio"]
fn records_from_a_real_service() {
    let file = std::env::temp_dir().join("tunes-sound.wav");
    let mut wav = wav_header(rate(), u64::from(HZ)).unwrap().to_vec();
    for number in 0..HZ {
        let sample = sound(number);
        wav.extend(sample.to_le_bytes());
        wav.extend((-sample).to_le_bytes());
    }
    std::fs::write(&file, wav).unwrap();
    let expected: Vec<i16> = (0..HZ).map(sound).collect();

    for output in ["tunes_first", "tunes_second"] {
        let name = format!("sink_name={output}");
        pactl(&["load-module", "module-null-sink", &name, "rate=48000"]);
    }
    pactl(&["set-default-sink", "tunes_first"]);
    thread::sleep(Duration::from_millis(500));
    let recorded = record_playback(&file);
    let first = recorded.iter().position(|sample| *sample != 0).unwrap();
    // PulseAudio leaves out the first moment of a sound that follows silence.
    let missing = recorded[first] as usize - 1;
    println!("the first {missing} of {HZ} samples are missing");
    assert!(missing <= HZ as usize / 20);
    let pairs = || recorded[first..].iter().zip(&expected[missing..]);
    let different = pairs().filter(|(is, was)| is != was).count();
    let place = pairs().position(|(is, was)| is != was);
    assert!(recorded.len() - first >= expected.len() - missing);
    assert!(
        place.is_none(),
        "not the played audio, unchanged: {different} samples differ, first at {place:?}: {:?}",
        place.map(|place| pairs().skip(place).take(6).collect::<Vec<_>>())
    );

    pactl(&["set-sink-mute", "tunes_first", "1"]);
    let muted = record_playback(&file).iter().any(|sample| *sample != 0);
    println!("muted output is still recorded: {muted}");
    pactl(&["set-sink-mute", "tunes_first", "0"]);
    measure_idle();

    let (capture, _reader) =
        Capture::start(&service().unwrap(), rate(), NonZeroUsize::MIN).unwrap();
    assert_eq!(capture.output(), "tunes_first");
    pactl(&["set-default-sink", "tunes_second"]);
    let changed = Instant::now();
    while capture.output() != "tunes_second" {
        assert!(changed.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(20));
    }
    println!("followed the default output in {:?}", changed.elapsed());
}
