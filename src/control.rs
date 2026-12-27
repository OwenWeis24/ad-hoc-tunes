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
    pub desired: Desired,
    pub observed: Observed,
    pub position_frames: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Start(Route),
    SwitchDestination(Destination),
    SetDesired(Desired),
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
    Position(u64),
    Failed(String),
    Ended,
}

/// Work for the engines. The executor must run effects in order and finish a
/// `Teardown` before it begins the `Launch` that follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Teardown(SessionId),
    Launch {
        session: SessionId,
        route: Route,
        desired: Desired,
        from_frame: u64,
    },
    SetDesired(SessionId, Desired),
}

/// Sole owner of playback state. It performs no I/O: it turns commands and
/// events into state changes and effects.
#[derive(Clone, Debug)]
pub struct Control {
    last_session: SessionId,
    playback: Option<Playback>,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            last_session: SessionId::FIRST,
            playback: None,
        }
    }
}

impl Control {
    pub fn playback(&self) -> Option<&Playback> {
        self.playback.as_ref()
    }

    pub fn command(&mut self, command: Command) -> Result<Vec<Effect>, RouteError> {
        Ok(match command {
            Command::Start(route) => self.launch(route, Desired::Playing, 0),
            Command::SwitchDestination(destination) => match &self.playback {
                Some(current) if *current.route.destination() != destination => {
                    let route = Route::new(current.route.source(), destination)?;
                    self.launch(route, current.desired, current.position_frames)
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
            EventKind::Position(frames) => current.position_frames = frames,
            EventKind::Failed(reason) => {
                current.observed = Observed::Failed(reason);
                return vec![Effect::Teardown(current.session)];
            }
            EventKind::Ended => return self.teardown().into_iter().collect(),
        }
        Vec::new()
    }

    fn launch(&mut self, route: Route, desired: Desired, from_frame: u64) -> Vec<Effect> {
        let mut effects: Vec<Effect> = self.teardown().into_iter().collect();
        self.last_session = self.last_session.next();
        let session = self.last_session;
        self.playback = Some(Playback {
            session,
            route: route.clone(),
            desired,
            observed: Observed::Starting,
            position_frames: from_frame,
        });
        effects.push(Effect::Launch {
            session,
            route,
            desired,
            from_frame,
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
