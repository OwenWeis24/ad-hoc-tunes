use super::*;
use crate::domain::{ConnectId, LocalDeviceId, Source, Udn};

fn local() -> Destination {
    Destination::Local(LocalDeviceId("hdmi".into()))
}

fn speaker() -> Destination {
    Destination::Renderer(Udn("uuid:gallery".into()))
}

fn connect() -> Destination {
    Destination::SpotifyConnect(ConnectId("phone".into()))
}

fn files_to(destination: Destination) -> Route {
    Route::new(Source::LocalFiles, destination).unwrap()
}

/// Stands in for the engines: tracks which sessions are really running.
#[derive(Clone, Default)]
struct World {
    live: Option<(SessionId, Route, usize, Desired)>,
}

impl World {
    fn run(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Teardown(session) => {
                    let (live, ..) = self.live.take().expect("teardown of nothing");
                    assert_eq!(live, session, "teardown of the wrong session");
                }
                Effect::Launch {
                    session,
                    route,
                    track,
                    desired,
                    ..
                } => {
                    assert!(self.live.is_none(), "two sessions would play at once");
                    self.live = Some((session, route, track, desired));
                }
                Effect::SetDesired(session, desired) => {
                    let live = self.live.as_mut().expect("command to nothing");
                    assert_eq!(live.0, session, "command to the wrong session");
                    live.3 = desired;
                }
            }
        }
    }

    fn agrees_with(&self, control: &Control) {
        let expected = control
            .playback()
            .filter(|p| !matches!(p.observed, Observed::Failed(_)))
            .map(|p| (p.session, p.route.clone(), p.track, p.desired));
        assert_eq!(self.live, expected);
    }
}

fn explore(control: &Control, world: &World, seen: &[SessionId], depth: u32, visited: &mut u64) {
    *visited += 1;
    if depth == 0 {
        return;
    }
    let commands = [
        Command::Start(files_to(local()), (0..3).collect(), 0),
        Command::Start(
            Route::new(Source::Spotify, speaker()).unwrap(),
            (0..1).collect(),
            0,
        ),
        Command::SwitchDestination(speaker()),
        Command::SwitchDestination(connect()),
        Command::SetDesired(Desired::Playing),
        Command::SetDesired(Desired::Paused),
        Command::Next,
        Command::Previous,
        Command::Play(1),
        Command::Order(vec![2, 0]),
        Command::Repeat(true),
        Command::Seek(Duration::from_secs(9)),
        Command::Stop,
    ];
    for command in commands {
        let (mut control, mut world, mut seen) = (control.clone(), world.clone(), seen.to_vec());
        let before = control.playback().cloned();
        match control.command(command) {
            Ok(effects) => world.run(effects),
            Err(_) => assert_eq!(control.playback(), before.as_ref()),
        }
        world.agrees_with(&control);
        if let Some(session) = control.playback().map(|p| p.session)
            && !seen.contains(&session)
        {
            seen.push(session);
        }
        explore(&control, &world, &seen, depth - 1, visited);
    }
    for &session in seen {
        for kind in [
            EventKind::Playing,
            EventKind::Paused,
            EventKind::Position(Duration::from_secs(7)),
            EventKind::Failed("x".into()),
            EventKind::Ended,
            EventKind::Unplayable,
        ] {
            let (mut control, mut world) = (control.clone(), world.clone());
            let before = control.playback().cloned();
            let stale = before.as_ref().is_none_or(|p| p.session != session);
            let effects = control.event(Event { session, kind });
            if stale {
                assert!(effects.is_empty(), "stale event caused work");
                assert_eq!(control.playback(), before.as_ref());
            }
            world.run(effects);
            world.agrees_with(&control);
            explore(&control, &world, seen, depth - 1, visited);
        }
    }
}

#[test]
fn every_short_history_keeps_one_session_and_ignores_stale_events() {
    let mut visited = 0;
    explore(&Control::default(), &World::default(), &[], 5, &mut visited);
    println!("histories explored: {visited}");
    assert!(visited > 100_000, "only {visited} histories explored");
}

#[test]
fn switching_output_keeps_position_and_pause() {
    let mut control = Control::default();
    control
        .command(Command::Start(files_to(local()), (0..1).collect(), 0))
        .unwrap();
    let first = control.playback().unwrap().session;
    control.event(Event {
        session: first,
        kind: EventKind::Position(Duration::from_secs(61)),
    });
    control
        .command(Command::SetDesired(Desired::Paused))
        .unwrap();

    let effects = control
        .command(Command::SwitchDestination(speaker()))
        .unwrap();

    let second = control.playback().unwrap().session;
    assert_eq!(
        effects,
        [
            Effect::Teardown(first),
            Effect::Launch {
                session: second,
                route: files_to(speaker()),
                track: 0,
                desired: Desired::Paused,
                from: Duration::from_secs(61),
            },
        ]
    );
}

#[test]
fn impossible_switch_leaves_playback_running() {
    let mut control = Control::default();
    control
        .command(Command::Start(files_to(local()), (0..1).collect(), 0))
        .unwrap();
    let before = control.playback().cloned();
    assert_eq!(
        control.command(Command::SwitchDestination(connect())),
        Err(RouteError::ConnectNeedsSpotify)
    );
    assert_eq!(control.playback().cloned(), before);
}

#[test]
fn the_queue_keeps_its_order_and_forgets_unplayable_tracks() {
    let mut control = Control::default();
    let command = |control: &mut Control, command| {
        control.command(command).unwrap();
        control.playback().map(|p| p.track)
    };
    let event = |control: &mut Control, kind| {
        let session = control.playback().unwrap().session;
        control.event(Event { session, kind });
        control.playback().map(|p| p.track)
    };
    let start = Command::Start(files_to(speaker()), (0..4).collect(), 0);
    assert_eq!(command(&mut control, start.clone()), Some(0));
    assert_eq!(command(&mut control, Command::Previous), Some(0));
    assert_eq!(event(&mut control, EventKind::Unplayable), Some(1));
    assert_eq!(event(&mut control, EventKind::Ended), Some(2));
    assert_eq!(event(&mut control, EventKind::Unplayable), Some(3));
    assert_eq!(command(&mut control, Command::Previous), Some(1));
    assert_eq!(command(&mut control, Command::Previous), Some(1));
    assert_eq!(command(&mut control, Command::Next), Some(3));
    assert_eq!(event(&mut control, EventKind::Ended), None);

    command(&mut control, start);
    assert_eq!(event(&mut control, EventKind::Failed("x".into())), Some(0));
    assert_eq!(command(&mut control, Command::Next), Some(1));
}

#[test]
fn seeking_keeps_the_track_and_pause_but_skipping_plays() {
    let mut control = Control::default();
    for command in [
        Command::Start(files_to(speaker()), (0..2).collect(), 0),
        Command::SetDesired(Desired::Paused),
        Command::Seek(Duration::from_secs(30)),
    ] {
        control.command(command).unwrap();
    }
    let playback = control.playback().unwrap();
    assert_eq!((playback.track, playback.desired), (0, Desired::Paused));
    assert_eq!(playback.position, Duration::from_secs(30));

    control.command(Command::Next).unwrap();
    let playback = control.playback().unwrap();
    assert_eq!((playback.track, playback.desired), (1, Desired::Playing));
    assert_eq!(playback.position, Duration::ZERO);
}

#[test]
fn a_new_order_and_repeat_decide_what_follows() {
    let mut control = Control::default();
    let mut track = |command| {
        control.command(command).unwrap();
        control.playback().map(|p| p.track)
    };
    let start = Command::Start(files_to(local()), vec![0, 1, 2, 3], 1);
    assert_eq!(track(start), Some(1));
    // The current track plays on, wherever it now stands.
    assert_eq!(track(Command::Order(vec![3, 1, 0, 2])), Some(1));
    assert_eq!(track(Command::Next), Some(0));
    assert_eq!(track(Command::Play(3)), Some(3));
    assert_eq!(track(Command::Play(9)), Some(3));
    assert_eq!(track(Command::Previous), Some(3));
    track(Command::Repeat(true));
    assert_eq!(track(Command::Previous), Some(2));
    assert_eq!(track(Command::Next), Some(3));
    track(Command::Repeat(false));
    track(Command::Play(2));
    assert_eq!(track(Command::Next), None);
}

#[test]
fn repeating_only_unplayable_tracks_comes_to_an_end() {
    let mut control = Control::default();
    control.command(Command::Repeat(true)).unwrap();
    let start = Command::Start(files_to(local()), vec![0, 1], 0);
    control.command(start).unwrap();
    for left in [Some(1), None] {
        let session = control.playback().unwrap().session;
        let kind = EventKind::Unplayable;
        control.event(Event { session, kind });
        assert_eq!(control.playback().map(|p| p.track), left);
    }
}
