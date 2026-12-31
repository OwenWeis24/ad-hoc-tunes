//! Discovery, selection and streaming against a simulated speaker.

mod mock;

use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
use std::ops::ControlFlow;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use ad_hoc_tunes::cast::{Failure, Timing};
use ad_hoc_tunes::discovery::Search;
use ad_hoc_tunes::sonos::{Error, GroupVolume, find, household};
use ad_hoc_tunes::stream::Delivery;
use ad_hoc_tunes::tone_stream::stream_tone;
use mock::{Behaviour, Mock, group, member, ssdp, ssdp_reply};

const FAST: Timing = Timing {
    poll: Duration::from_millis(50),
    start: Duration::from_millis(1500),
    grace: Duration::from_secs(5),
};

fn gallery(behaviour: Behaviour) -> Mock {
    Mock::start(behaviour, |here| {
        group("R_1", &member("R_1", "Gallery", here, ""))
    })
}

fn search(target: SocketAddrV4, window_ms: u64) -> Search {
    Search {
        interfaces: vec![Ipv4Addr::LOCALHOST],
        target,
        reply_port: 0,
        window: Duration::from_millis(window_ms),
    }
}

fn free_port() -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap().port()
}

fn stream(mock: &Mock) -> (Result<(), Failure>, Vec<Delivery>) {
    let mut seen = Vec::new();
    let result = stream_tone(mock.address, 0, 3, FAST, |delivery| seen.push(delivery));
    (result, seen)
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ad-hoc-tunes"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn search_reports_each_speaker_once_without_naming_a_player() {
    let mock = gallery(Behaviour::Normal);
    let dead = SocketAddrV4::new(Ipv4Addr::LOCALHOST, free_port());
    let target = ssdp(vec![
        b"\xff\xfe garbage".to_vec(),
        ssdp_reply(SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 9), 1400)),
        ssdp_reply(dead),
        ssdp_reply(mock.address),
        ssdp_reply(mock.address),
    ]);
    let mut found = Vec::new();
    let report = find(&search(target, 1300), &[], |speaker, _| {
        found.push((speaker.room.clone(), speaker.address));
        ControlFlow::Continue(())
    });
    assert_eq!(found, [("Gallery".to_owned(), mock.address)]);
    let failed: Vec<_> = report
        .unreachable
        .iter()
        .map(|(address, _)| *address)
        .collect();
    assert_eq!(failed, [dead]);
    // Three searches in 1.3 s, each answered by five packets.
    let attempt = &report.attempts[0];
    assert_eq!((attempt.sent, attempt.replies, attempt.ignored), (3, 9, 6));
}

#[test]
fn a_known_speaker_is_there_at_once_and_a_lost_one_is_not_missed() {
    let mock = gallery(Behaviour::Normal);
    let silent = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let silent = SocketAddrV4::new(Ipv4Addr::LOCALHOST, silent.local_addr().unwrap().port());
    let dead = SocketAddrV4::new(Ipv4Addr::LOCALHOST, free_port());
    let known = [silent, dead, mock.address];
    let start = Instant::now();
    let mut found = Vec::new();
    // Nobody answers the search itself.
    let report = find(&search(ssdp(vec![]), 300), &known, |speaker, _| {
        found.push((speaker.room.clone(), start.elapsed()));
        ControlFlow::Continue(())
    });
    assert_eq!(found.len(), 1);
    assert!(found[0].1 < Duration::from_millis(200), "{found:?}");
    assert!(report.unreachable.is_empty());
}

#[test]
fn a_silent_device_delays_nobody_and_a_match_ends_the_search() {
    let mock = gallery(Behaviour::Normal);
    // Accepts connections and never answers.
    let silent = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let silent_address =
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, silent.local_addr().unwrap().port());
    let target = ssdp(vec![ssdp_reply(silent_address), ssdp_reply(mock.address)]);
    let start = Instant::now();
    let mut first = None;
    find(&search(target, 30_000), &[], |_, _| {
        first = Some(start.elapsed());
        ControlFlow::Break(())
    });
    assert!(first.unwrap() < Duration::from_secs(1));
    assert!(start.elapsed() < Duration::from_secs(6));
}

#[test]
fn an_unusable_interface_does_not_stop_the_others() {
    let mock = gallery(Behaviour::Normal);
    let mut search = search(ssdp(vec![ssdp_reply(mock.address)]), 400);
    search.interfaces.insert(0, Ipv4Addr::new(192, 0, 2, 77));
    let mut count = 0;
    let report = find(&search, &[], |_, _| {
        count += 1;
        ControlFlow::Continue(())
    });
    assert_eq!(count, 1);

    let failed: Vec<_> = report.attempts.iter().map(|a| a.error.is_some()).collect();
    assert_eq!(failed, [true, false]);
}

#[test]
fn an_unanswered_search_shows_that_it_was_sent() {
    let report = find(&search(ssdp(vec![]), 300), &[], |_, _| {
        ControlFlow::Continue(())
    });
    let text = report.attempts[0].to_string();
    assert!(text.starts_with("from 127.0.0.1: 1 requests sent, 0 replies on UDP port"));
}

#[test]
fn an_address_that_is_not_a_sonos_player_is_an_error() {
    let dead = SocketAddrV4::new(Ipv4Addr::LOCALHOST, free_port());
    assert!(matches!(household(dead), Err(Error::Unreachable(_))));
    let empty = Mock::start(Behaviour::Normal, |_| "<ZoneGroups/>".into());
    assert!(matches!(household(empty.address), Err(Error::NotSonos(_))));
}

#[test]
fn accepting_the_stream_is_not_streaming() {
    let mock = gallery(Behaviour::NeverFetches);
    let (result, seen) = stream(&mock);
    assert!(
        matches!(result, Err(Failure::NeverFetched { .. })),
        "{result:?}"
    );
    assert_eq!(seen, [Delivery::AcceptedButNotFetched]);
    assert_eq!(mock.actions(), ["SetAVTransportURI", "Play", "Stop"]);
}

#[test]
fn failures_after_the_fetch_are_told_apart() {
    let mock = gallery(Behaviour::FetchesWithoutPlaying);
    let (result, _) = stream(&mock);
    assert!(matches!(result, Err(Failure::NeverPlayed)), "{result:?}");

    let mock = gallery(Behaviour::StopsEarly);
    let (result, _) = stream(&mock);
    assert!(matches!(result, Err(Failure::StoppedEarly)), "{result:?}");
}

#[test]
fn a_refused_stream_reports_the_speakers_error_code() {
    let mock = gallery(Behaviour::RefusesUri);
    let (result, seen) = stream(&mock);
    match result {
        Err(Failure::Speaker(Error::Refused { action, code })) => {
            assert_eq!((action, code.as_str()), ("SetAVTransportURI", "714"));
        }
        other => panic!("{other:?}"),
    }
    assert!(seen.is_empty());
}

#[test]
fn other_music_started_meanwhile_is_left_alone() {
    let mock = gallery(Behaviour::PlaysSomethingElse);
    let (result, _) = stream(&mock);
    assert!(matches!(result, Err(Failure::Replaced)), "{result:?}");
    assert_eq!(mock.actions(), ["SetAVTransportURI", "Play"]);
    assert_eq!(mock.state.lock().unwrap().transport, "PLAYING");
}

#[test]
fn a_typed_ip_streams_the_exact_tone_through_the_group_coordinator() {
    let coordinator = gallery(Behaviour::Normal);
    let leader = coordinator.address;
    let kitchen = Mock::start(Behaviour::Normal, |here| {
        let members = member("R_1", "Gallery", leader, "") + &member("R_2", "Kitchen", here, "");
        group("R_1", &members)
    });
    let typed = kitchen.address.to_string();

    let listed = run(&["speakers", &typed]);
    let text = String::from_utf8(listed.stdout).unwrap();
    assert!(listed.status.success());
    assert!(
        text.contains(&format!("{leader}  Gallery  (grouped with Kitchen)\n")),
        "{text}"
    );
    assert!(
        text.contains(&format!("{typed}  Kitchen  (grouped with Gallery)\n")),
        "{text}"
    );

    let port = free_port().to_string();
    let output = run(&["stream-tone", &typed, "3", "--port", &port]);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(text.contains("reports PLAYING"), "{text}");
    assert!(text.contains("Its group will play too: Gallery"), "{text}");
    assert!(kitchen.actions().is_empty());
    assert_eq!(coordinator.actions(), ["SetAVTransportURI", "Play"]);

    let state = coordinator.state.lock().unwrap();
    assert!(state.uri.contains(&format!("127.0.0.1:{port}/stream/")));
    let file = std::env::temp_dir().join(format!("ad-hoc-tunes-{}-ref.wav", std::process::id()));
    assert!(
        run(&["test-tone", file.to_str().unwrap(), "3"])
            .status
            .success()
    );
    let reference = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert_eq!(reference.len(), 44 + 3 * 44_100 * 4);
    assert!(
        state.pulled == reference,
        "the speaker received different bytes"
    );
}

#[test]
fn a_busy_port_fails_before_the_speaker_is_touched() {
    let mock = gallery(Behaviour::Normal);
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = taken.local_addr().unwrap().port();
    let result = stream_tone(mock.address, port, 3, FAST, |_| {});
    assert!(matches!(result, Err(Failure::Listen(..))), "{result:?}");
    assert!(mock.actions().is_empty());
}

#[test]
fn bad_arguments_exit_with_usage() {
    for args in [
        &["speakers", "Gallery"][..],
        &["stream-tone"],
        &["stream-tone", "Gallery", "2"],
        &["stream-tone", "Gallery", "601"],
        &["stream-tone", "Gallery", "--port", "0"],
        &["stream-tone", "Gallery", "5", "--port"],
    ] {
        assert_eq!(run(args).status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn the_volume_of_a_group_is_read_and_changed_in_steps() {
    let mock = gallery(Behaviour::Normal);
    let volume = GroupVolume::new(mock.address);
    assert_eq!(volume.get().unwrap(), 20);
    assert_eq!(volume.change(2).unwrap(), 22);
    assert_eq!(volume.change(-40).unwrap(), 0);
    assert_eq!(volume.get().unwrap(), 0);
}
