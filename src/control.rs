use std::time::Duration;

use crate::domain::{Destination, Route, RouteError, SessionId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Desired {
    Playing,
    Paused,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Observed {
    Starting,
    Playing,
    Paused,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Playback {
    pub session: SessionId,
    pub route: Route,
    /// Which of the tracks given to `Command::Start` this is.
    pub track: usize,
    pub desired: Desired,
    pub observed: Observed,
    pub position: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Plays this many tracks, numbered from 0, in order. A source without
    /// tracks of its own counts as one.
    Start(Route, usize),
    SwitchDestination(Destination),
    SetDesired(Desired),
    /// Plays the next track, or stops after the last one.
    Next,
    /// Plays the previous track, or the first one again.
    Previous,
    /// Moves within the current track, which stays paused if it is.
    Seek(Duration),
    Stop,
}

/// A report from an engine, tagged with the session that produced it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub session: SessionId,
    pub kind: EventKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
    Playing,
    Paused,
    Position(Duration),
    Failed(String),
    /// The track played to its end; the next one follows.
    Ended,
    /// The track cannot be played. It leaves the queue and the next one follows.
    Unplayable,
}

/// Work for the engines. The executor must run effects in order and finish a
/// `Teardown` before it begins the `Launch` that follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Teardown(SessionId),
    Launch {
        session: SessionId,
        route: Route,
        track: usize,
        desired: Desired,
        from: Duration,
    },
    SetDesired(SessionId, Desired),
}

/// Sole owner of playback state. It performs no I/O: it turns commands and
/// events into state changes and effects.
#[derive(Clone, Debug)]
pub struct Control {
    last_session: SessionId,
    playback: Option<Playback>,
    /// Tracks that may still be played, in order.
    queue: Vec<usize>,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            last_session: SessionId::FIRST,
            playback: None,
            queue: Vec::new(),
        }
    }
}

impl Control {
    pub fn playback(&self) -> Option<&Playback> {
        self.playback.as_ref()
    }

    pub fn command(&mut self, command: Command) -> Result<Vec<Effect>, RouteError> {
        Ok(match command {
            Command::Start(route, tracks) => {
                self.queue = (0..tracks).collect();
                self.play(route, self.queue.first().copied(), Desired::Playing)
            }
            Command::SwitchDestination(destination) => match &self.playback {
                Some(current) if *current.route.destination() != destination => {
                    let route = Route::new(current.route.source(), destination)?;
                    self.launch(route, current.track, current.desired, current.position)
                }
                _ => Vec::new(),
            },
            Command::SetDesired(desired) => match &mut self.playback {
                Some(current) if current.desired != desired => {
                    current.desired = desired;
                    if matches!(current.observed, Observed::Failed(_)) {
                        Vec::new()
                    } else {
                        vec![Effect::SetDesired(current.session, desired)]
                    }
                }
                _ => Vec::new(),
            },
            Command::Next => match &self.playback {
                Some(current) => {
                    let next = self.after(current.track);
                    self.play(current.route.clone(), next, Desired::Playing)
                }
                None => Vec::new(),
            },
            Command::Previous => match &self.playback {
                Some(current) => {
                    let before = self.queue.iter().rfind(|track| **track < current.track);
                    let track = before.copied().unwrap_or(current.track);
                    self.play(current.route.clone(), Some(track), Desired::Playing)
                }
                None => Vec::new(),
            },
            Command::Seek(to) => match &self.playback {
                Some(current) => {
                    self.launch(current.route.clone(), current.track, current.desired, to)
                }
                None => Vec::new(),
            },
            Command::Stop => self.teardown().into_iter().collect(),
        })
    }

    pub fn event(&mut self, event: Event) -> Vec<Effect> {
        let Some(current) = &mut self.playback else {
            return Vec::new();
        };
        if current.session != event.session || matches!(current.observed, Observed::Failed(_)) {
            return Vec::new();
        }
        match event.kind {
            EventKind::Playing => current.observed = Observed::Playing,
            EventKind::Paused => current.observed = Observed::Paused,
            EventKind::Position(position) => current.position = position,
            EventKind::Failed(reason) => {
                current.observed = Observed::Failed(reason);
                return vec![Effect::Teardown(current.session)];
            }
            kind @ (EventKind::Ended | EventKind::Unplayable) => {
                let (route, track, desired) =
                    (current.route.clone(), current.track, current.desired);
                if kind == EventKind::Unplayable {
                    self.queue.retain(|other| *other != track);
                }
                return self.play(route, self.after(track), desired);
            }
        }
        Vec::new()
    }

    fn after(&self, track: usize) -> Option<usize> {
        self.queue.iter().copied().find(|other| *other > track)
    }

    /// Plays a track from its start, or stops if there is none.
    fn play(&mut self, route: Route, track: Option<usize>, desired: Desired) -> Vec<Effect> {
        match track {
            Some(track) => self.launch(route, track, desired, Duration::ZERO),
            None => self.teardown().into_iter().collect(),
        }
    }

    fn launch(
        &mut self,
        route: Route,
        track: usize,
        desired: Desired,
        from: Duration,
    ) -> Vec<Effect> {
        let mut effects: Vec<Effect> = self.teardown().into_iter().collect();
        self.last_session = self.last_session.next();
        let session = self.last_session;
        self.playback = Some(Playback {
            session,
            route: route.clone(),
            track,
            desired,
            observed: Observed::Starting,
            position: from,
        });
        effects.push(Effect::Launch {
            session,
            route,
            track,
            desired,
            from,
        });
        effects
    }

    /// A failed session was already torn down when its failure arrived.
    fn teardown(&mut self) -> Option<Effect> {
        let old = self.playback.take()?;
        (!matches!(old.observed, Observed::Failed(_))).then_some(Effect::Teardown(old.session))
    }
}

#[cfg(test)]
mod tests;
