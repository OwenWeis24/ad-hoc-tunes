//! Finds out when a speaker plays what, from positions in whole seconds.
//!
//! An answer of 7 seconds says that the beginning was heard between 7 and 8
//! seconds ago. Asking again just when the next second may begin tells which half
//! of that is true, so a few questions narrow it down to the time an answer takes.

use std::time::{Duration, Instant};

const SECOND: Duration = Duration::from_secs(1);
/// Good enough for the eye.
const TIGHT: Duration = Duration::from_millis(50);
/// On a network that is too slow for that, this many questions must do.
const MOST_PROBES: u32 = 12;
/// The clocks of speaker and computer drift apart by this at most between polls.
const SLIP: Duration = Duration::from_millis(100);

/// When the beginning of the resource was heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeline {
    pub zero: Instant,
    /// How far off that can be, either way.
    pub within: Duration,
}

impl Timeline {
    pub fn is_settled(&self) -> bool {
        self.within <= TIGHT
    }
}

#[derive(Debug, Default)]
pub(super) struct Clock {
    /// The beginning was between these.
    window: Option<(Instant, Instant)>,
    probe: Option<Instant>,
    probes: u32,
}

impl Clock {
    /// `position` is what the speaker said at some time between the other two.
    pub fn observe(&mut self, asked: Instant, answered: Instant, position: Duration) {
        self.probe = None;
        let earliest = asked.checked_sub(position + SECOND);
        let (Some(from), Some(to)) = (earliest, answered.checked_sub(position)) else {
            // Before the computer was switched on.
            return;
        };
        let meet = |(a, b): (Instant, Instant)| {
            let both = (a.max(from), b.min(to));
            (both.0 <= both.1).then_some(both)
        };
        self.window = match self.window {
            None => Some((from, to)),
            Some(old) => meet(old).or_else(|| {
                // It drifted a little, or it stuttered and all is new.
                self.probes = 0;
                let wider = old.0.checked_sub(SLIP).map(|from| (from, old.1 + SLIP));
                wider.and_then(meet).or(Some((from, to)))
            }),
        };
    }

    pub fn timeline(&self) -> Option<Timeline> {
        self.window.map(|(from, to)| {
            let within = (to - from) / 2;
            Timeline {
                zero: from + within,
                within,
            }
        })
    }

    /// When the next question tells the most. `None` if there is no need.
    pub fn next_probe(&mut self, now: Instant) -> Option<Instant> {
        let timeline = self.timeline()?;
        if timeline.is_settled() || self.probes >= MOST_PROBES {
            return None;
        }
        if self.probe.is_none() {
            let since = now.saturating_duration_since(timeline.zero);
            self.probe = Some(timeline.zero + SECOND * (since.as_secs() as u32 + 1));
            self.probes += 1;
        }
        self.probe
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// Asks like a player does, of a speaker that began `begin` after `start`.
    fn run(clock: &mut Clock, start: Instant, begin: Duration, from: u32, trip: Duration) -> u32 {
        let mut now = start + MS * from;
        let mut asked = 0;
        for _ in 0..40 {
            let next = clock.next_probe(now);
            if next.is_none() && clock.window.is_some() && asked > 0 {
                break;
            }
            now = next.unwrap_or(now);
            // The speaker answers somewhere on the way.
            let said = (now + trip / 3).duration_since(start + begin).as_secs();
            clock.observe(now, now + trip, Duration::from_secs(said));
            now += trip;
            asked += 1;
        }
        asked
    }

    #[test]
    fn whole_seconds_are_enough_to_find_the_beginning() {
        let start = Instant::now();
        for begin in [0, 130, 499, 500, 777, 1999] {
            for trip in [2, 15, 40] {
                let mut clock = Clock::default();
                let asked = run(&mut clock, start, MS * begin, 4210, MS * trip);
                let found = clock.timeline().unwrap();
                assert!(asked <= 9, "{asked} questions");
                assert!(found.is_settled(), "{found:?}");
                let truth = start + MS * begin;
                let error = found.zero.max(truth) - found.zero.min(truth);
                assert!(error <= found.within, "{error:?} {found:?}");
            }
        }
    }

    #[test]
    fn a_stutter_is_noticed_and_measured_again() {
        let start = Instant::now();
        let mut clock = Clock::default();
        run(&mut clock, start, MS * 300, 4000, MS * 10);
        // An answer that fits changes nothing.
        let before = clock.timeline();
        clock.observe(start + MS * 9800, start + MS * 9810, Duration::from_secs(9));
        assert_eq!(clock.timeline(), before);
        // It stood still for 1.6 seconds.
        run(&mut clock, start, MS * 1900, 20_000, MS * 10);
        let found = clock.timeline().unwrap();
        assert!(found.is_settled());
        assert!((found.zero - start).abs_diff(MS * 1900) <= found.within);
    }

    #[test]
    fn a_slow_network_is_not_asked_for_ever() {
        let mut clock = Clock::default();
        assert!(run(&mut clock, Instant::now(), MS, 3000, MS * 400) <= MOST_PROBES + 1);
        assert!(!clock.timeline().unwrap().is_settled());
    }
}
