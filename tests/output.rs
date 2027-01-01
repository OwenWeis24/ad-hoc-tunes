//! Playing on this computer. Most tests simulate the sound service; the ignored
//! one plays through a real PipeWire or PulseAudio. For Windows and
//! macOS see `tests/windows.rs` and `tests/macos.rs`.
#![cfg(all(unix, not(target_os = "macos")))]

use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use ad_hoc_tunes::audio::Frame;
use ad_hoc_tunes::cast::Timing;
use ad_hoc_tunes::media::Track;
use ad_hoc_tunes::output::{change_volume, service, sinks};
use ad_hoc_tunes::player::{Error, Input, Notice, Place, Plan, Player};
use pulseaudio::protocol::{self, Command as Pulse};

const V: u16 = protocol::MAX_VERSION;
const FRAME: u64 = 8;
/// The simulated service plays this many times faster than real time.
const SPEED: f64 = 4.0;

struct Service {
    path: PathBuf,
    streams: Arc<Mutex<Vec<Stream>>>,
    clients: Arc<Mutex<Vec<UnixStream>>>,
}

/// One playback stream, and everything that was sent to it.
#[derive(Clone, Default)]
struct Stream {
    sink: String,
    rate: u32,
    data: Vec<u8>,
    played: u64,
    requested: u64,
    corked: bool,
    /// The number of the request to say when everything is played.
    drain: Option<u32>,
    closed: bool,
}

impl Service {
    fn start() -> Self {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("tunes-out-{}-{number}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let this = Self {
            path,
            streams: Arc::default(),
            clients: Arc::default(),
        };
        let (streams, clients) = (Arc::clone(&this.streams), Arc::clone(&this.clients));
        thread::spawn(move || {
            for client in listener.incoming() {
                let client = client.unwrap();
                clients.lock().unwrap().push(client.try_clone().unwrap());
                let streams = Arc::clone(&streams);
                thread::spawn(move || serve(&client, &streams));
            }
        });
        this
    }

    fn place(&self, sink: Option<&str>) -> Place {
        Place::Computer {
            service: self.path.clone(),
            sink: sink.map(str::to_owned),
        }
    }

    fn streams(&self) -> Vec<Stream> {
        self.streams.lock().unwrap().clone()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn serve(client: &UnixStream, streams: &Arc<Mutex<Vec<Stream>>>) {
    let mut input = BufReader::new(client.try_clone().unwrap());
    let mut mine = None;
    let mut message = Vec::new();
    while let Ok(head) = protocol::read_descriptor(&mut input) {
        message.clear();
        protocol::write_descriptor(&mut message, &head).unwrap();
        message.resize(20 + head.length as usize, 0);
        if std::io::Read::read_exact(&mut input, &mut message[20..]).is_err() {
            break;
        }
        // Also keeps the messages of the two threads apart.
        let mut streams_now = streams.lock().unwrap();
        if head.channel != u32::MAX {
            let index: usize = mine.unwrap();
            streams_now[index].data.extend(&message[20..]);
            continue;
        }
        let (number, command) = protocol::read_command_message(&mut &message[..], V).unwrap();
        let mut out = client;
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
            Pulse::CreatePlaybackStream(wanted) => {
                let requested = wanted.buffer_attr.target_length;
                let index = streams_now.len();
                mine = Some(index);
                streams_now.push(Stream {
                    sink: wanted.sink_name.unwrap_or_default().into_string().unwrap(),
                    rate: wanted.sample_spec.sample_rate,
                    requested: requested.into(),
                    ..Default::default()
                });
                let reply = protocol::CreatePlaybackStreamReply {
                    channel: 5,
                    requested_bytes: requested,
                    sample_spec: wanted.sample_spec,
                    channel_map: wanted.channel_map,
                    ..Default::default()
                };
                protocol::write_reply_message(&mut out, number, &reply, V).unwrap();
                let (client, streams) = (client.try_clone().unwrap(), Arc::clone(streams));
                thread::spawn(move || play(&client, &streams, index));
            }
            Pulse::CorkPlaybackStream(params) => {
                streams_now[mine.unwrap()].corked = params.cork;
                let _ = protocol::write_ack_message(&mut out, number);
            }
            Pulse::DrainPlaybackStream(_) => {
                streams_now[mine.unwrap()].drain = Some(number);
            }
            Pulse::DeletePlaybackStream(_) => {
                streams_now[mine.unwrap()].closed = true;
                let _ = protocol::write_ack_message(&mut out, number);
            }
            Pulse::GetPlaybackLatency(_) => {
                let stream = &streams_now[mine.unwrap()];
                let reply = protocol::PlaybackLatency {
                    sink_usec: 0,
                    source_usec: 0,
                    playing: !stream.corked && stream.played > 0,
                    local_time: SystemTime::now(),
                    remote_time: SystemTime::now(),
                    write_offset: stream.data.len() as i64,
                    read_offset: stream.played as i64,
                    underrun_for: 0,
                    playing_for: 0,
                };
                // The player may leave without waiting for this answer.
                let _ = protocol::write_reply_message(&mut out, number, &reply, V);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    if let Some(index) = mine {
        streams.lock().unwrap()[index].closed = true;
    }
}

/// Uses up the audio at a steady speed and asks for as much again.
fn play(client: &UnixStream, streams: &Mutex<Vec<Stream>>, index: usize) {
    let mut last = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(5));
        let mut streams = streams.lock().unwrap();
        let stream = &mut streams[index];
        if stream.closed {
            return;
        }
        let time = std::mem::replace(&mut last, Instant::now()).elapsed();
        if stream.corked {
            continue;
        }
        let frames = (time.as_secs_f64() * SPEED * f64::from(stream.rate)) as u64;
        let bytes = (frames * FRAME).min(stream.data.len() as u64 - stream.played);
        stream.played += bytes;
        stream.requested += bytes;
        let mut out = client;
        // Nothing may be sent beyond what was asked for.
        assert!(stream.data.len() as u64 <= stream.requested);
        let result = if stream.played == stream.data.len() as u64
            && let Some(number) = stream.drain.take()
        {
            protocol::write_ack_message(&mut out, number)
        } else if bytes > 0 && stream.drain.is_none() {
            let request = Pulse::Request(protocol::Request {
                channel: 5,
                length: bytes as u32,
            });
            protocol::write_command_message(&mut out, u32::MAX, &request, V)
        } else {
            Ok(())
        };
        if result.is_err() {
            return;
        }
    }
}

struct Session {
    input: Sender<Input>,
    notices: Receiver<String>,
    result: JoinHandle<Result<usize, Error>>,
}

impl Session {
    fn start(plan: Plan, place: Place) -> Self {
        let (input, inputs) = channel();
        let (sender, notices) = channel();
        let notify = move |notice: Notice<'_>| {
            let text = match notice {
                Notice::Track { number, .. } => format!("track {number}"),
                Notice::Playing(at) => format!("playing {}", at.as_secs()),
                Notice::Paused(at) => format!("paused {}", at.as_secs()),
                Notice::Status {
                    position, sound, ..
                } => {
                    format!("status {} {}", position.as_secs(), sound.len())
                }
                Notice::Unplayable { number, .. } => format!("unplayable {number}"),
                Notice::Damaged(_) => "damaged".into(),
                Notice::CutShort(reason) => format!("cut short: {reason}"),
                Notice::NoVolume => "no volume".into(),
            };
            let _ = sender.send(text);
        };
        let player = Player::new(plan, place, Timing::default(), notify).unwrap();
        Self {
            input,
            notices,
            result: thread::spawn(move || player.run(&inputs)),
        }
    }

    fn send(&self, input: Input) {
        self.input.send(input).unwrap();
    }

    fn expect(&self, expected: &str) -> String {
        let notice = self.notices.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(notice.starts_with(expected), "{notice}, not {expected}");
        notice
    }

    fn finish(self) -> (Vec<String>, Result<usize, Error>) {
        let result = self.result.join().unwrap();
        (self.notices.iter().collect(), result)
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/audio")
        .join(name)
}

/// The decoded file as the service should receive it.
fn expected(file: &Path, from: u64) -> Vec<u8> {
    let track = Track::open(file).unwrap();
    let mut reader = track.read_from(from).unwrap();
    let mut data = Vec::new();
    while let Some(block) = reader.next_block().unwrap() {
        for Frame { left, right } in block {
            data.extend(left.to_le_bytes());
            data.extend(right.to_le_bytes());
        }
    }
    data
}

/// A quiet or loud file that is removed again.
struct Temporary(PathBuf);

impl Temporary {
    fn new(name: &str, seconds: u32) -> Self {
        let name = format!("tunes-out-{}-{name}.wav", std::process::id());
        let path = std::env::temp_dir().join(name);
        let data: Vec<u8> = (0..seconds * 44_100).flat_map(u32::to_le_bytes).collect();
        let rate = ad_hoc_tunes::domain::SampleRate::CD;
        let header = ad_hoc_tunes::stream::wav_header(rate, data.len() as u64 / 4).unwrap();
        std::fs::write(&path, [&header, &data[..]].concat()).unwrap();
        Self(path)
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn a_queue_arrives_complete_and_unchanged() {
    let service = Service::start();
    let files = vec![
        fixture("tone.flac"),
        "missing.mp3".into(),
        fixture("tone.opus"),
    ];
    let session = Session::start(Plan::new(files.clone()), service.place(Some("hdmi")));
    let (notices, result) = session.finish();
    assert_eq!(result.unwrap(), 2);
    let kinds: Vec<&str> = notices.iter().map(|n| &n[..n.len().min(7)]).collect();
    assert_eq!(
        kinds,
        ["track 1", "playing", "unplaya", "track 3", "playing"]
    );
    let streams = service.streams();
    assert_eq!(streams.len(), 2);
    for (stream, file) in streams.iter().zip([&files[0], &files[2]]) {
        assert_eq!(stream.sink, "hdmi");
        assert!(stream.data == expected(file, 0), "{}", file.display());
        assert_eq!(stream.played, stream.data.len() as u64);
    }
}

#[test]
fn tracks_of_one_rate_follow_without_a_gap() {
    let service = Service::start();
    let files = [Temporary::new("join-a", 2), Temporary::new("join-b", 3)];
    let paths: Vec<PathBuf> = files.iter().map(|file| file.0.clone()).collect();
    let session = Session::start(Plan::new(paths.clone()), service.place(None));
    let (notices, result) = session.finish();
    assert_eq!(result.unwrap(), 2);
    assert_eq!(notices, ["track 1", "playing 0", "track 2", "playing 0"]);
    let streams = service.streams();
    assert_eq!(streams.len(), 1);
    let both = [expected(&paths[0], 0), expected(&paths[1], 0)].concat();
    assert!(streams[0].data == both);
}

#[test]
fn what_follows_can_still_be_changed() {
    let service = Service::start();
    let files = [
        Temporary::new("change-a", 4),
        Temporary::new("change-b", 2),
        Temporary::new("change-c", 3),
    ];
    let paths: Vec<PathBuf> = files.iter().map(|file| file.0.clone()).collect();
    let session = Session::start(Plan::new(paths.clone()), service.place(None));
    session.expect("track 1");
    session.expect("playing");
    thread::sleep(Duration::from_millis(200));
    session.send(Input::Order(vec![0, 2]));
    let (notices, result) = session.finish();
    assert_eq!(result.unwrap(), 2);
    assert_eq!(notices, ["track 3", "playing 0"]);
    let streams = service.streams();
    let both = [expected(&paths[0], 0), expected(&paths[2], 0)].concat();
    assert!(streams.len() == 1 && streams[0].data == both);
}

#[test]
fn pause_holds_and_resume_loses_nothing() {
    let service = Service::start();
    let file = Temporary::new("pause", 6);
    let session = Session::start(Plan::new(vec![file.0.clone()]), service.place(None));
    session.expect("track 1");
    session.expect("playing");
    thread::sleep(Duration::from_millis(300));
    session.send(Input::PauseOrResume);
    session.expect("paused");
    let held = service.streams()[0].played;
    thread::sleep(Duration::from_millis(200));
    assert_eq!(service.streams()[0].played, held);
    session.send(Input::PauseOrResume);
    session.expect("playing");
    session.finish().1.unwrap();
    let streams = service.streams();
    assert_eq!(streams.len(), 1);
    // Not named, so that the service moves it along with the default output.
    assert_eq!(streams[0].sink, "");
    assert!(streams[0].data == expected(&file.0, 0));
}

#[test]
fn seeking_starts_again_at_the_exact_frame_and_status_has_sound() {
    let service = Service::start();
    let file = Temporary::new("seek", 12);
    let session = Session::start(Plan::new(vec![file.0.clone()]), service.place(None));
    session.expect("track 1");
    session.expect("playing");
    session.send(Input::JumpTo(Duration::from_secs(5)));
    session.expect("playing 5");
    thread::sleep(Duration::from_millis(200));
    // Asking often must not keep the player from looking after the output.
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(10));
        session.send(Input::Status);
    }
    let mut last = String::new();
    for _ in 0..20 {
        last = session.expect("status");
    }
    assert!(last.ends_with(" 2048"), "{last}");
    session.send(Input::Quit);
    session.finish().1.unwrap();
    let streams = service.streams();
    let whole = expected(&file.0, 5 * 44_100);
    assert!(!streams[1].data.is_empty() && whole.starts_with(&streams[1].data));
}

#[test]
fn moving_to_another_output_keeps_the_position() {
    let service = Service::start();
    let file = Temporary::new("move", 12);
    let session = Session::start(Plan::new(vec![file.0.clone()]), service.place(Some("a")));
    session.expect("track 1");
    session.expect("playing");
    session.send(Input::JumpTo(Duration::from_secs(6)));
    session.expect("playing 6");
    session.send(Input::Move(service.place(Some("b"))));
    session.expect("playing 6");
    session.send(Input::Quit);
    session.finish().1.unwrap();
    let streams = service.streams();
    assert_eq!(streams[2].sink, "b");
    let whole = expected(&file.0, 6 * 44_100);
    assert_ne!(streams[2].data.len(), 0);
    // It can continue a moment later than the start of the seek.
    let part = &streams[2].data[..64];
    let at = whole
        .chunks(8)
        .position(|frame| frame == &part[..8])
        .unwrap();
    assert!(at < 44_100 && whole[at * 8..].starts_with(&streams[2].data));
}

#[test]
fn volume_glides_down_without_changing_the_length() {
    let service = Service::start();
    let file = Temporary::new("volume", 6);
    let session = Session::start(Plan::new(vec![file.0.clone()]), service.place(None));
    session.expect("track 1");
    session.expect("playing");
    session.send(Input::Volume(0));
    session.finish().1.unwrap();
    let data = &service.streams()[0].data;
    let whole = expected(&file.0, 0);
    assert_eq!(data.len(), whole.len());
    assert_eq!(data[..800], whole[..800]);
    assert!(
        data[data.len() - 800..]
            .iter()
            .all(|byte| *byte & 0x7f == 0)
    );
}

#[test]
fn repeat_starts_over_and_order_is_followed() {
    let service = Service::start();
    let mut plan = Plan::new(vec![fixture("tone.flac"), fixture("tone.ogg")]);
    plan.order = vec![1, 0];
    plan.repeat = true;
    let session = Session::start(plan, service.place(None));
    for expected in [
        "track 2", "playing", "track 1", "playing", "track 2", "playing",
    ] {
        session.expect(expected);
    }
    session.send(Input::Repeat(false));
    session.send(Input::Play(0));
    session.expect("track 1");
    session.expect("playing");
    session.finish().1.unwrap();
}

#[test]
fn a_cut_off_file_is_reported_and_the_queue_goes_on() {
    let service = Service::start();
    let whole = std::fs::read(fixture("tone.flac")).unwrap();
    let cut = Temporary::new("cut", 0);
    let path = cut.0.with_extension("flac");
    std::fs::write(&path, &whole[..whole.len() / 2]).unwrap();
    let files = vec![path.clone(), fixture("tone.ogg")];
    let (notices, result) = Session::start(Plan::new(files), service.place(None)).finish();
    std::fs::remove_file(path).unwrap();
    assert!(notices[2].starts_with("cut short"), "{notices:?}");
    assert_eq!(notices[3], "track 2");
    result.unwrap();
}

#[test]
fn a_service_that_goes_away_is_an_error() {
    let service = Service::start();
    let file = Temporary::new("gone", 12);
    let session = Session::start(Plan::new(vec![file.0.clone()]), service.place(None));
    session.expect("track 1");
    session.expect("playing");
    for client in service.clients.lock().unwrap().iter() {
        client.shutdown(std::net::Shutdown::Both).unwrap();
    }
    assert!(matches!(session.finish().1, Err(Error::Computer(_))));
}

fn pactl(arguments: &[&str]) -> String {
    let output = Command::new("pactl").args(arguments).output().unwrap();
    assert!(output.status.success(), "pactl {arguments:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// All tests with a real service change its default output, so only one may run at
/// a time. One that failed does not stop the others.
fn real_service() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Needs a throwaway sound service, because it adds an output.
#[test]
#[ignore = "needs PipeWire or PulseAudio"]
fn real_service_plays_everything_at_the_right_speed() {
    let _alone = real_service();
    let module = pactl(&["load-module", "module-null-sink", "sink_name=tunes_out"]);
    let path = service().unwrap();
    let found = sinks(&path).unwrap();
    assert!(
        found.iter().any(|sink| sink.name == "tunes_out"),
        "{found:?}"
    );

    let file = Temporary::new("real", 5);
    let place = Place::Computer {
        service: path,
        sink: Some("tunes_out".into()),
    };
    let start = Instant::now();
    let session = Session::start(Plan::new(vec![file.0.clone()]), place);
    session.expect("track 1");
    session.expect("playing 0");
    println!("playing after {:?}", start.elapsed());
    thread::sleep(Duration::from_millis(1500));
    session.send(Input::Status);
    let status = session.expect("status 1");
    assert!(status.ends_with(" 2048"), "{status}");
    session.send(Input::PauseOrResume);
    session.expect("paused 1");
    thread::sleep(Duration::from_millis(700));
    session.send(Input::PauseOrResume);
    session.expect("playing 1");
    session.finish().1.unwrap();
    let time = start.elapsed();
    println!("5 s with a pause of 0.7 s took {time:?}");
    // An idle output without hardware needs up to 2 s to begin, for any program.
    assert!((5.5..8.5).contains(&time.as_secs_f64()), "{time:?}");
    pactl(&["unload-module", &module]);
}

/// Changes the volume only of the output that it adds itself.
#[test]
#[ignore = "needs PipeWire or PulseAudio"]
fn real_service_is_switched_and_gets_its_output_back() {
    let _alone = real_service();
    let default = || pactl(&["get-default-sink"]).trim().to_owned();
    let path = service().unwrap();
    let before = default();
    {
        let program = Path::new(env!("CARGO_BIN_EXE_ad-hoc-tunes"));
        let _detour = ad_hoc_tunes::detour::Detour::start(program).unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        while default() == before && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(default() == "ad-hoc-tunes", "{}", default());
        // Nobody should choose it, so it is not listed.
        assert!(sinks(&path).unwrap().iter().all(|sink| !sink.is_default));
        assert_eq!(change_volume(&path, None, 0).unwrap().percent, 100);
        assert_eq!(change_volume(&path, None, -35).unwrap().percent, 65);
        assert_eq!(change_volume(&path, None, 90).unwrap().percent, 100);
    }
    let until = Instant::now() + Duration::from_secs(3);
    while default() != before && Instant::now() < until {
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(default(), before);
    assert!(!pactl(&["list", "short", "modules"]).contains("ad-hoc-tunes"));
}

/// Every way for the process that holds the output to end, and an output that was
/// left behind by an earlier run.
#[test]
#[ignore = "needs PipeWire or PulseAudio"]
fn real_service_gets_its_output_back_however_the_holder_ends() {
    let _alone = real_service();
    let default = || pactl(&["get-default-sink"]).trim().to_owned();
    let left = || pactl(&["list", "short", "modules"]).contains("ad-hoc-tunes");
    let restored = |before: &str| {
        let until = Instant::now() + Duration::from_secs(3);
        while (default() != before || left()) && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        default() == before && !left()
    };
    let hold = || {
        let mut holder = std::process::Command::new(env!("CARGO_BIN_EXE_ad-hoc-tunes"))
            .arg("hold-output")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let answer = holder.stdout.take().unwrap();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(answer), &mut line).unwrap();
        assert_eq!(line, "ready\n");
        holder
    };
    let before = default();
    for signal in ["TERM", "HUP", "INT", "QUIT"] {
        let mut holder = hold();
        assert!(left());
        let id = holder.id().to_string();
        std::process::Command::new("kill")
            .args(["-s", signal, &id])
            .status()
            .unwrap();
        assert!(holder.wait().unwrap().success(), "{signal}");
        assert!(restored(&before), "{signal}: {}", default());
    }

    // While one is at work, its output is not taken for a leftover.
    let mut holder = hold();
    assert!(!ad_hoc_tunes::detour::recover().unwrap());
    assert!(left());
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert!(left(), "nothing can clean up after SIGKILL");
    assert!(ad_hoc_tunes::detour::recover().unwrap());
    assert!(restored(&before), "{}", default());

    // Choosing a speaker again right after that works too, and goes back to the
    // output from before and not to the leftover.
    let mut holder = hold();
    holder.kill().unwrap();
    holder.wait().unwrap();
    let program = Path::new(env!("CARGO_BIN_EXE_ad-hoc-tunes"));
    drop(ad_hoc_tunes::detour::Detour::start(program).unwrap());
    assert!(restored(&before), "{}", default());
}

/// The loudest sample that an output gets in half a second.
fn peak(sink: &str) -> u16 {
    let mut recorder = std::process::Command::new("parec")
        .args(["--format=s16le", "--latency-msec=20"])
        .args(["-d", &format!("{sink}.monitor")])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut data = vec![0; 44_100 * 2 * 2 / 2];
    std::io::Read::read_exact(&mut recorder.stdout.take().unwrap(), &mut data).unwrap();
    recorder.kill().unwrap();
    recorder.wait().unwrap();
    data.chunks(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs())
        .max()
        .unwrap()
}

/// Sound from another program reaches exactly the output that was chosen.
#[test]
#[ignore = "needs PipeWire or PulseAudio"]
fn real_service_passes_the_sound_to_the_chosen_output() {
    let _alone = real_service();
    let before = pactl(&["get-default-sink"]).trim().to_owned();
    let modules = ["ad_hoc_one", "ad_hoc_two"].map(|name| {
        let name = format!("sink_name={name}");
        pactl(&["load-module", "module-null-sink", &name])
            .trim()
            .to_owned()
    });
    pactl(&["set-default-sink", "ad_hoc_one"]);
    thread::sleep(Duration::from_millis(300));
    let folder = std::env::temp_dir().join(format!("pass-{}.wav", std::process::id()));
    let program = env!("CARGO_BIN_EXE_ad-hoc-tunes");
    let written = std::process::Command::new(program)
        .arg("test-tone")
        .args([folder.to_str().unwrap(), "30"])
        .status();
    assert!(written.unwrap().success());
    let mut other = std::process::Command::new("paplay")
        .arg(&folder)
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(500));

    let heard = |one: bool, two: bool, when: &str| {
        // PulseAudio keeps 2 s ready for an output without hardware.
        let until = Instant::now() + Duration::from_secs(6);
        loop {
            let got = (peak("ad_hoc_one"), peak("ad_hoc_two"));
            if (got.0 > 1000, got.1 > 1000) == (one, two) {
                break;
            }
            assert!(Instant::now() < until, "{when}: {got:?}");
        }
    };
    {
        let mut detour = ad_hoc_tunes::detour::Detour::start(Path::new(program)).unwrap();
        heard(true, false, "at the start");
        assert_eq!(detour.pass_to(Some("ad_hoc_two")).unwrap(), "ad_hoc_two");
        heard(false, true, "the other output");
        detour.keep().unwrap();
        heard(false, false, "for a speaker");
        assert!(peak("ad-hoc-tunes") > 1000);
        assert_eq!(detour.pass_to(None).unwrap(), "ad_hoc_one");
        heard(true, false, "back");
        assert_eq!(detour.pass_to(Some("unplugged")).unwrap(), "ad_hoc_one");
        assert_eq!(pactl(&["get-default-sink"]).trim(), "ad-hoc-tunes");
    }
    thread::sleep(Duration::from_millis(300));
    assert_eq!(pactl(&["get-default-sink"]).trim(), "ad_hoc_one");
    heard(true, false, "after the end");
    other.kill().unwrap();
    other.wait().unwrap();
    std::fs::remove_file(folder).unwrap();
    // Without any output there was none to go back to, or only a stand-in that the
    // service makes again by itself.
    let sinks = pactl(&["list", "short", "sinks"]);
    if sinks
        .lines()
        .any(|line| line.split('\t').nth(1) == Some(&before))
    {
        pactl(&["set-default-sink", &before]);
    }
    for module in modules {
        pactl(&["unload-module", &module]);
    }
}
