//! Playing files with controls, against a simulated speaker.

mod mock;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ad_hoc_tunes::cast::{Failure, Timing};
use ad_hoc_tunes::domain::Udn;
use ad_hoc_tunes::media::Track;
use ad_hoc_tunes::player::{Error, Input, Notice, Place, Plan, Player};
use mock::{Behaviour, Mock, group, member};

const FAST: Timing = Timing {
    poll: Duration::from_millis(40),
    start: Duration::from_millis(1500),
    grace: Duration::from_secs(5),
};

fn speaker(behaviour: Behaviour) -> Mock {
    Mock::start(behaviour, |here| {
        group("R_1", &member("R_1", "Gallery", here, ""))
    })
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/audio")
        .join(name)
}

/// A folder that is removed again, for files made by one test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("ad-hoc-tunes-player-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// Ten seconds in which every frame is different.
    fn long(&self, name: &str) -> (PathBuf, Vec<u8>) {
        let data: Vec<u8> = (0..441_000u32).flat_map(u32::to_le_bytes).collect();
        let bytes = wav(&data);
        let path = self.0.join(name);
        std::fs::write(&path, &bytes).unwrap();
        (path, bytes)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wav(data: &[u8]) -> Vec<u8> {
    let rate = ad_hoc_tunes::domain::SampleRate::CD;
    let header = ad_hoc_tunes::stream::wav_header(rate, data.len() as u64 / 4).unwrap();
    [&header, data].concat()
}

struct Session {
    input: Sender<Input>,
    notices: Receiver<String>,
    result: JoinHandle<Result<usize, Error>>,
}

impl Session {
    fn start(mock: &Mock, files: Vec<PathBuf>) -> Self {
        let (input, inputs) = channel();
        let (sender, notices) = channel();
        let notify = move |notice: Notice<'_>| {
            let text = match notice {
                Notice::Track { number, track } => format!("track {number} {}", track.label()),
                Notice::Playing(at) => format!("playing {}", at.as_secs()),
                Notice::Paused(at) => format!("paused {}", at.as_secs()),
                Notice::Status {
                    position, paused, ..
                } => {
                    format!("status {} {paused}", position.as_secs())
                }
                Notice::Unplayable { .. } => "unplayable".into(),
                Notice::Damaged(_) => "damaged".into(),
                Notice::CutShort(reason) => format!("cut short: {reason}"),
                Notice::NoVolume => "no volume".into(),
            };
            let _ = sender.send(text);
        };
        let place = Place::Speaker {
            udn: Udn("R_1".into()),
            coordinator: mock.address,
            port: 0,
        };
        let player = Player::new(Plan::new(files), place, FAST, notify).unwrap();
        Self {
            input,
            notices,
            result: thread::spawn(move || player.run(&inputs)),
        }
    }

    fn send(&self, input: Input) {
        self.input.send(input).unwrap();
    }

    fn next(&self) -> String {
        self.notices.recv_timeout(Duration::from_secs(8)).unwrap()
    }

    fn expect(&self, expected: &[&str]) {
        for expected in expected {
            let notice = self.next();
            assert!(matches(&notice, expected), "{notice}, not {expected}");
        }
    }

    /// Everything still to come, and the result.
    fn finish(self) -> (Vec<String>, Result<usize, Error>) {
        let result = self.result.join().unwrap();
        (self.notices.iter().collect(), result)
    }
}

/// On a busy machine the fast speaker gets ahead before it is first asked, so
/// a playing position may be late. The bytes received show the exact position.
fn matches(notice: &str, expected: &str) -> bool {
    let playing = |text: &str| text.strip_prefix("playing ")?.parse::<u64>().ok();
    match (playing(notice), playing(expected)) {
        (Some(got), Some(from)) => (from..from + 5).contains(&got),
        _ => notice == expected,
    }
}

fn seconds(count: u64) -> Duration {
    Duration::from_secs(count)
}

fn streams(mock: &Mock) -> Vec<Vec<u8>> {
    mock.state.lock().unwrap().streams.clone()
}

fn transport(mock: &Mock) -> &'static str {
    mock.state.lock().unwrap().transport
}

#[test]
fn a_queue_plays_in_order_and_skips_what_it_cannot_play() {
    let mock = speaker(Behaviour::Music);
    let folder = Folder::new("queue");
    let broken = folder.0.join("broken.mp3");
    std::fs::write(&broken, "nothing").unwrap();
    let files = vec![
        fixture("tone.flac"),
        broken.clone(),
        fixture("tagged.mp3"),
        broken,
    ];
    let (notices, result) = Session::start(&mock, files).finish();
    let expected = [
        "track 1 tone.flac",
        "playing 0",
        "unplayable",
        "track 3 Test Artist - Rising Tone",
        "playing 0",
        "unplayable",
    ];
    assert_eq!(notices.len(), expected.len(), "{notices:?}");
    for (notice, expected) in notices.iter().zip(expected) {
        assert!(matches(notice, expected), "{notices:?}");
    }
    assert_eq!(result.unwrap(), 2);
    // Nothing is stopped: each track played to its end.
    assert_eq!(
        mock.actions(),
        ["SetAVTransportURI", "Play", "SetAVTransportURI", "Play"]
    );
    let received = streams(&mock);
    for (stream, name) in received.iter().zip(["tone.flac", "tagged.mp3"]) {
        let track = Track::open(&fixture(name)).unwrap();
        let mut reader = track.read_from(0).unwrap();
        let mut data = Vec::new();
        while let Some(block) = reader.next_block().unwrap() {
            data.extend(block.iter().flat_map(|frame| frame.to_s16le()));
        }
        assert!(*stream == wav(&data), "{name}");
    }
}

#[test]
fn pausing_holds_the_position_and_resuming_loses_nothing() {
    for (behaviour, reconnects) in [
        (Behaviour::Music, false),
        (Behaviour::MusicReconnects, true),
    ] {
        let mock = speaker(behaviour);
        let folder = Folder::new(&format!("pause-{reconnects}"));
        let (file, bytes) = folder.long("long.wav");
        let session = Session::start(&mock, vec![file]);
        session.expect(&["track 1 long.wav", "playing 0"]);
        thread::sleep(Duration::from_millis(400));
        session.send(Input::PauseOrResume);
        assert!(session.next().starts_with("paused "));

        let held = streams(&mock)[0].len();
        thread::sleep(Duration::from_millis(300));
        assert_eq!(streams(&mock)[0].len(), held);
        assert!(!session.result.is_finished());
        session.send(Input::PauseOrResume);
        assert!(session.next().starts_with("playing "));
        assert_eq!(session.finish().1.unwrap(), 1);

        assert!(streams(&mock)[0] == bytes, "{behaviour:?}");
        assert_eq!(
            mock.actions(),
            ["SetAVTransportURI", "Play", "Pause", "Play"]
        );
        let ranges = mock.state.lock().unwrap().ranges.clone();
        assert_eq!(ranges.len(), 1 + usize::from(reconnects), "{ranges:?}");
    }
}

#[test]
fn a_speaker_that_cannot_pause_is_stopped_and_started_again_in_place() {
    let mock = speaker(Behaviour::MusicCannotPause);
    let folder = Folder::new("no-pause");
    let (file, bytes) = folder.long("long.wav");
    let session = Session::start(&mock, vec![file]);
    session.expect(&["track 1 long.wav", "playing 0"]);
    // A busy machine makes the fast speaker slower.
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        session.send(Input::Status);
        let status = session.next();
        let position = status.strip_prefix("status ").unwrap();
        if !position.starts_with(['0', '1']) {
            break;
        }
        assert!(Instant::now() < until, "{status}");
        thread::sleep(Duration::from_millis(20));
    }
    session.send(Input::PauseOrResume);
    let paused = session.next();
    let position: usize = paused.strip_prefix("paused ").unwrap().parse().unwrap();
    assert!(position >= 2, "{paused}");
    assert_eq!(transport(&mock), "STOPPED");

    session.send(Input::PauseOrResume);
    session.expect(&[&format!("playing {position}")]);
    session.finish().1.unwrap();
    let received = streams(&mock);
    assert!(received[1][44..] == bytes[44 + position * 176_400..]);
}

#[test]
fn seeking_lands_on_the_exact_frame_and_keeps_a_pause() {
    let mock = speaker(Behaviour::Music);
    let folder = Folder::new("seek");
    let (file, bytes) = folder.long("long.wav");
    let session = Session::start(&mock, vec![file, fixture("tone.flac")]);
    session.expect(&["track 1 long.wav", "playing 0"]);
    session.send(Input::JumpTo(seconds(5)));
    session.expect(&["playing 5"]);
    thread::sleep(Duration::from_millis(100));
    session.send(Input::PauseOrResume);
    session.next();
    session.send(Input::JumpTo(seconds(8)));
    session.expect(&["paused 8"]);
    assert_eq!(transport(&mock), "STOPPED");
    session.send(Input::Back(seconds(1)));
    session.expect(&["paused 7"]);
    session.send(Input::Status);
    session.expect(&["status 7 true"]);
    session.send(Input::PauseOrResume);
    session.expect(&["playing 7"]);
    thread::sleep(Duration::from_millis(100));
    // Past the end means the next track.
    session.send(Input::Forward(seconds(60)));
    session.expect(&["track 2 tone.flac", "playing 0"]);
    session.finish().1.unwrap();

    let received = streams(&mock);
    assert_eq!(received.len(), 4);
    for (stream, second) in [(1, 5), (2, 7)] {
        let got = &received[stream][44..];
        let expected = &bytes[44 + second * 176_400..];
        assert!(!got.is_empty() && expected.starts_with(got));
    }
}

#[test]
fn next_previous_and_quit() {
    let mock = speaker(Behaviour::Music);
    let folder = Folder::new("skip");
    let files = ["a.wav", "b.wav"].map(|name| folder.long(name).0);
    let session = Session::start(&mock, files.to_vec());
    session.expect(&["track 1 a.wav", "playing 0"]);
    session.send(Input::Next);
    session.expect(&["track 2 b.wav", "playing 0"]);
    session.send(Input::Previous);
    session.expect(&["track 1 a.wav", "playing 0"]);
    session.send(Input::JumpTo(seconds(6)));
    session.expect(&["playing 6"]);
    // Late in a track, going back restarts it.
    session.send(Input::Next);
    session.expect(&["track 2 b.wav", "playing 0"]);
    session.send(Input::JumpTo(seconds(4)));
    session.expect(&["playing 4"]);
    session.send(Input::Previous);
    session.expect(&["track 2 b.wav", "playing 0"]);
    session.send(Input::Quit);
    session.finish().1.unwrap();
    assert_eq!(transport(&mock), "STOPPED");
    assert_eq!(mock.actions().last().unwrap(), "Stop");
}

#[test]
fn a_pause_from_the_sonos_app_is_followed() {
    let mock = speaker(Behaviour::Music);
    let folder = Folder::new("app");
    let session = Session::start(&mock, vec![folder.long("long.wav").0]);
    session.expect(&["track 1 long.wav", "playing 0"]);
    mock.state.lock().unwrap().transport = "PAUSED_PLAYBACK";
    assert!(session.next().starts_with("paused "));
    mock.state.lock().unwrap().transport = "PLAYING";
    assert!(session.next().starts_with("playing "));
    mock.state.lock().unwrap().transport = "PAUSED_PLAYBACK";
    assert!(session.next().starts_with("paused "));
    // Our own command resumes what the app paused.
    session.send(Input::PauseOrResume);
    assert!(session.next().starts_with("playing "));
    session.finish().1.unwrap();
    assert_eq!(mock.actions(), ["SetAVTransportURI", "Play", "Play"]);
}

#[test]
fn a_paused_speaker_that_gives_up_can_still_be_resumed() {
    let mock = speaker(Behaviour::Music);
    let folder = Folder::new("gave-up");
    let session = Session::start(&mock, vec![folder.long("long.wav").0]);
    session.expect(&["track 1 long.wav", "playing 0"]);
    session.send(Input::JumpTo(seconds(5)));
    session.expect(&["playing 5"]);
    session.send(Input::PauseOrResume);
    assert!(session.next().starts_with("paused "));
    mock.state.lock().unwrap().transport = "STOPPED";
    session.send(Input::PauseOrResume);
    assert!(session.next().starts_with("playing "));
    session.finish().1.unwrap();
    assert_eq!(streams(&mock).len(), 3);
}

#[test]
fn a_track_too_short_to_be_seen_playing_does_not_end_the_queue() {
    let mock = speaker(Behaviour::Music);
    let folder = Folder::new("blink");
    let blink = folder.0.join("blink.wav");
    std::fs::write(&blink, wav(&[1; 4 * 3000])).unwrap();
    let (notices, result) = Session::start(&mock, vec![blink, fixture("tone.flac")]).finish();
    assert!(notices.contains(&"track 2 tone.flac".into()), "{notices:?}");
    assert_eq!(result.unwrap(), 2);
}

#[test]
fn a_cut_off_file_is_reported_and_the_queue_goes_on() {
    let mock = speaker(Behaviour::Music);
    let folder = Folder::new("cut");
    let whole = std::fs::read(fixture("tone.flac")).unwrap();
    let cut = folder.0.join("cut.flac");
    std::fs::write(&cut, &whole[..whole.len() / 2]).unwrap();
    let (notices, result) = Session::start(&mock, vec![cut, fixture("tone.ogg")]).finish();
    assert!(notices[2].starts_with("cut short"), "{notices:?}");
    assert_eq!(notices[3], "track 2 Test Artist - Rising Tone");
    result.unwrap();
}

#[test]
fn other_music_started_by_someone_else_ends_playback_untouched() {
    let mock = speaker(Behaviour::Music);
    let folder = Folder::new("replaced");
    let session = Session::start(&mock, vec![folder.long("long.wav").0]);
    session.expect(&["track 1 long.wav", "playing 0"]);
    mock.state.lock().unwrap().uri = "x-sonos-spotify:other".into();
    assert!(matches!(
        session.finish().1,
        Err(Error::Speaker(Failure::Replaced))
    ));
    assert_eq!(mock.actions(), ["SetAVTransportURI", "Play"]);
}

#[test]
fn a_speaker_that_stops_by_itself_is_an_error() {
    let mock = speaker(Behaviour::Music);
    let folder = Folder::new("stopped");
    let session = Session::start(&mock, vec![folder.long("long.wav").0]);
    session.expect(&["track 1 long.wav", "playing 0"]);
    mock.state.lock().unwrap().transport = "STOPPED";
    assert!(matches!(
        session.finish().1,
        Err(Error::Speaker(Failure::StoppedEarly))
    ));
}

#[test]
fn the_program_plays_a_folder_and_obeys_typed_commands() {
    let mock = speaker(Behaviour::Music);
    let folder = Folder::new("program");
    folder.long("2 long.wav");
    folder.long("10 last.wav");
    std::fs::write(folder.0.join("1 broken.mp3"), "nothing").unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    drop(listener);

    let mut program = Command::new(env!("CARGO_BIN_EXE_ad-hoc-tunes"))
        .args(["play", &mock.address.to_string(), "--port", &port])
        .arg(&folder.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = program.stdin.take().unwrap();
    while transport(&mock) != "PLAYING" && program.try_wait().unwrap().is_none() {
        thread::sleep(Duration::from_millis(10));
    }
    stdin.write_all(b"what\n0:07\n").unwrap();
    // Closing the input leaves the music playing.
    drop(stdin);
    let output = program.wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{text}\n{errors}");
    assert!(text.contains("[2/3] 2 long.wav (0:10)"), "{text}");
    assert!(text.contains("Playing from 0:0"), "{text}");
    assert!(text.contains("[3/3] 10 last.wav (0:10)"), "{text}");
    assert!(errors.contains("Skipped ") && errors.contains("1 broken.mp3"));
}

#[test]
fn nothing_to_play_is_an_error_before_the_speaker_is_asked() {
    let folder = Folder::new("nothing");
    let run = |arguments: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ad-hoc-tunes"));
        command.arg("play").args(arguments).output().unwrap()
    };
    let empty = run(&["127.0.0.1:9", folder.0.to_str().unwrap()]);
    assert_eq!(empty.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&empty.stderr).contains("no music files"));
    for arguments in [
        &[][..],
        &["--on", "Gallery"],
        &["Gallery", "--port", "0", "x"],
    ] {
        assert_eq!(run(arguments).status.code(), Some(2), "{arguments:?}");
    }
}
