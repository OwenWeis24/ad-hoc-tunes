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
    pub track: usize,
    pub desired: Desired,
    pub observed: Observed,
    pub position: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Plays these tracks in this order, beginning at the given place in it. A
    /// source without tracks of its own counts as one.
    Start(Route, Vec<usize>, usize),
    /// Changes what follows the current track, which plays on.
    Order(Vec<usize>),
    /// Whether the first track follows the last one.
    Repeat(bool),
    /// Plays one track of the queue. Ignored if it is not in there.
    Play(usize),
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
    repeat: bool,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            last_session: SessionId::FIRST,
            playback: None,
            queue: Vec::new(),
            repeat: false,
        }
    }
}

impl Control {
    pub fn playback(&self) -> Option<&Playback> {
        self.playback.as_ref()
    }

    pub fn command(&mut self, command: Command) -> Result<Vec<Effect>, RouteError> {
        Ok(match command {
            Command::Start(route, queue, first) => {
                self.queue = queue;
                self.play(route, self.queue.get(first).copied(), Desired::Playing)
            }
            Command::Order(queue) => {
                self.queue = queue;
                Vec::new()
            }
            Command::Repeat(repeat) => {
                self.repeat = repeat;
                Vec::new()
            }
            Command::Play(track) => match &self.playback {
                Some(current) if self.queue.contains(&track) => {
                    self.play(current.route.clone(), Some(track), Desired::Playing)
                }
                _ => Vec::new(),
            },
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
                    let place = self.place(current.track);
                    let before = match place {
                        Some(0) if self.repeat => self.queue.last(),
                        Some(place) => place.checked_sub(1).and_then(|p| self.queue.get(p)),
                        None => None,
                    };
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
                let mut next = self.after(track);
                if kind == EventKind::Unplayable {
                    self.queue.retain(|other| *other != track);
                    next = next.filter(|next| *next != track);
                }
                return self.play(route, next, desired);
            }
        }
        Vec::new()
    }

    /// The track that follows the current one if nothing changes.
    pub fn upcoming(&self) -> Option<usize> {
        self.after(self.playback.as_ref()?.track)
    }

    fn after(&self, track: usize) -> Option<usize> {
        let next = self.place(track).map_or(0, |place| place + 1);
        let first = self.queue.first().filter(|_| self.repeat);
        self.queue.get(next).or(first).copied()
    }

    fn place(&self, track: usize) -> Option<usize> {
        self.queue.iter().position(|other| *other == track)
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
