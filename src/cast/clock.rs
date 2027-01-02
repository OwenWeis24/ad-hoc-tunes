//! Finds out when a speaker plays what, from positions in whole seconds.
//!
//! An answer of 7 seconds says that the beginning was heard between 7 and 8
//! seconds ago. Asking again just when the next second may begin tells which half
//! of that is true, so a few questions narrow it down to the time an answer takes.

use std::time::{Duration, Instant};

const SECOND: Duration = Duration::from_secs(1);
/// Good enough for the eye.
const TIGHT: Duration = Duration::from_millis(50);
/// On a network that is too slow for that, this many questions in a row must do.
const MOST_PROBES: u32 = 12;
/// How long a confirmed answer is trusted before both of its ends are checked again.
const REST: Duration = Duration::from_secs(5);
/// How far an answer that does not fit moves the limits at first. Each further one
/// doubles it, up to the last value; beyond that, everything is measured again.
const SLIP: Duration = Duration::from_millis(20);
const MOST_SLIP: Duration = Duration::from_millis(160);
/// The two ends of the window.
const ENDS: u8 = 2;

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

#[derive(Debug)]
pub(super) struct Clock {
    /// The beginning was between these.
    window: Option<(Instant, Instant)>,
    /// When to ask next, if that has been decided.
    probe: Option<Instant>,
    probes: u32,
    /// Ends of the window to confirm before the next rest: the later one first.
    unchecked: u8,
    /// No questions before this.
    rest: Option<Instant>,
    slip: Duration,
    /// How long the last answer took.
    trip: Duration,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            window: None,
            probe: None,
            probes: 0,
            unchecked: ENDS,
            rest: None,
            slip: SLIP,
            trip: Duration::ZERO,
        }
    }
}

impl Clock {
    /// `position` is what the speaker said at some time between the other two.
    pub fn observe(&mut self, asked: Instant, answered: Instant, position: Duration) {
        let was_settled = self.timeline().is_some_and(|line| line.is_settled());
        let was_due = self.take_probe(asked);
        self.trip = answered.saturating_duration_since(asked);
        let earliest = asked.checked_sub(position + SECOND);
        let (Some(from), Some(to)) = (earliest, answered.checked_sub(position)) else {
            // Before the computer was switched on.
            return;
        };
        let meet = |(a, b): (Instant, Instant)| {
            let both = (a.max(from), b.min(to));
            (both.0 <= both.1).then_some(both)
        };
        let Some(old) = self.window else {
            self.window = Some((from, to));
            return;
        };
        if let Some(both) = meet(old) {
            self.window = Some(both);
            if was_due && was_settled {
                self.unchecked -= 1;
                if self.unchecked == 0 {
                    self.unchecked = ENDS;
                    self.rest = Some(answered + REST);
                    self.slip = SLIP;
                }
            }
            return;
        }
        // It drifted a little, or it stuttered and all is new.
        (self.probes, self.unchecked, self.rest) = (0, ENDS, None);
        let wider = old.0.checked_sub(self.slip).map(|a| (a, old.1 + self.slip));
        let near = wider.filter(|_| self.slip <= MOST_SLIP).and_then(meet);
        self.slip = if near.is_some() { self.slip * 2 } else { SLIP };
        self.window = near.or(Some((from, to)));
    }

    /// A question without a useful answer. What is known stays, and the next one
    /// waits for the next second.
    pub fn missed(&mut self, asked: Instant) {
        self.take_probe(asked);
    }

    /// Whether this question was the planned one, and not that of a poll before it.
    fn take_probe(&mut self, asked: Instant) -> bool {
        let was_due = self.probe.take().is_some_and(|probe| asked >= probe);
        if was_due {
            self.probes += 1;
            if self.probes >= MOST_PROBES {
                // From now on, only now and then.
                self.probes = MOST_PROBES - 1;
                self.rest = Some(asked + REST);
            }
        }
        was_due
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

    /// When the next question tells the most. `None` before the first answer.
    pub fn next_probe(&mut self, now: Instant) -> Option<Instant> {
        if self.probe.is_none() {
            let (from, to) = self.window?;
            let line = self.timeline()?;
            // The middle halves the window. Just outside its ends, every answer is
            // known beforehand, unless the speaker has moved.
            let place = match (line.is_settled(), self.unchecked) {
                (false, _) => line.zero,
                (true, ENDS) => to,
                (true, _) => from.checked_sub(self.trip * 2)?,
            };
            let after = self.rest.map_or(now, |rest| rest.max(now));
            let since = after.saturating_duration_since(place);
            self.probe = Some(place + SECOND * (since.as_secs() as u32 + 1));
        }
        self.probe
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// A speaker whose stream began `zero(t)` after the start, asked as `Cast` and
    /// `stream_system` do. `trip` and `lost` depend on the number of the question.
    struct Run {
        start: Instant,
        clock: Clock,
        now: Duration,
        next_poll: Duration,
        asked: u32,
        probes: u32,
    }

    impl Run {
        fn new() -> Self {
            Self {
                // Positions go back to before the start.
                start: Instant::now() + SECOND * 100,
                clock: Clock::default(),
                now: MS * 4210,
                next_poll: MS * 4210,
                asked: 0,
                probes: 0,
            }
        }

        /// Asks once.
        fn step(
            &mut self,
            zero: &impl Fn(Duration) -> Duration,
            trip: &impl Fn(u32) -> Option<Duration>,
        ) {
            let probe = self.clock.next_probe(self.start + self.now);
            let probe = probe.map(|probe| probe.saturating_duration_since(self.start));
            let probe = probe.filter(|probe| *probe < self.next_poll);
            let asked = probe.unwrap_or(self.next_poll).max(self.now);
            self.asked += 1;
            self.probes += u32::from(probe.is_some());
            let instant = self.start + asked;
            match trip(self.asked) {
                Some(trip) => {
                    // The speaker answers somewhere on the way.
                    let said = asked + trip / 3;
                    let position = Duration::from_secs((said - zero(said)).as_secs());
                    self.clock.observe(instant, instant + trip, position);
                    self.now = asked + trip;
                }
                None => {
                    self.clock.missed(instant);
                    self.now = asked + MS;
                }
            }
            if probe.is_none() {
                // Not a divider of a second, as with a real poll.
                self.next_poll = self.now + MS * 513;
            }
        }

        fn error(&self, zero: Duration) -> Option<Duration> {
            let line = self.clock.timeline().filter(Timeline::is_settled)?;
            Some((line.zero - self.start).abs_diff(zero))
        }
    }

    #[test]
    fn whole_seconds_are_enough_to_find_the_beginning() {
        for begin in [0, 130, 499, 500, 777, 1999] {
            for trip in [2, 15, 40] {
                let mut run = Run::new();
                while run.error(MS * begin).is_none() {
                    run.step(&|_| MS * begin, &|_| Some(MS * trip));
                    assert!(run.now < SECOND * 13, "{begin} {trip}");
                }
                let within = run.clock.timeline().unwrap().within;
                assert!(run.error(MS * begin).unwrap() <= within);
            }
        }
    }

    #[test]
    fn it_is_checked_again_and_again_at_a_low_price() {
        let mut run = Run::new();
        while run.now < SECOND * 600 {
            run.step(&|_| MS * 1300, &|n| Some(MS * (4 + n * 7 % 12)));
        }
        assert!(run.error(MS * 1300).unwrap() <= MS * 20);
        // At least every 10 seconds, and much rarer than the polls.
        assert!((60..=200).contains(&run.probes), "{} probes", run.probes);
    }

    #[test]
    fn a_jump_is_noticed_and_measured_again() {
        for by in [-250, -100, -60, 60, 100, 250, 600, 1500] {
            let after = MS * (2300 + by) as u32;
            let zero = |at| if at < SECOND * 60 { MS * 2300 } else { after };
            let mut run = Run::new();
            while run.now < SECOND * 80 {
                run.step(&zero, &|n| Some(MS * (4 + n * 7 % 12)));
            }
            let error = run.error(after);
            assert!(error.is_some_and(|error| error < TIGHT), "{by}: {error:?}");
        }
    }

    #[test]
    fn slow_drift_is_followed() {
        // More than the clocks of real devices differ.
        for faster in [false, true] {
            let zero = |at: Duration| match faster {
                true => SECOND * 2 - at / 10_000,
                false => SECOND * 2 + at / 10_000,
            };
            let mut run = Run::new();
            while run.now < SECOND * 3600 {
                run.step(&zero, &|n| Some(MS * (4 + n * 7 % 12)));
                if let Some(error) = run.error(zero(run.now)) {
                    assert!(error < TIGHT, "{error:?} at {:?}", run.now);
                }
            }
        }
    }

    #[test]
    fn lost_and_late_answers_change_nothing() {
        let mut run = Run::new();
        while run.now < SECOND * 600 {
            run.step(&|_| MS * 1300, &|n| match n % 10 {
                3 => None,
                7 => Some(MS * 400),
                _ => Some(MS * 10),
            });
            if let Some(error) = run.error(MS * 1300) {
                assert!(error < TIGHT, "{error:?} at {:?}", run.now);
            }
        }
        assert!(run.error(MS * 1300).is_some());
    }

    #[test]
    fn a_question_without_an_answer_is_not_repeated_at_once() {
        let mut run = Run::new();
        run.step(&|_| MS, &|_| Some(MS * 10));
        for _ in 0..30 {
            let now = run.start + run.now;
            let probe = run.clock.next_probe(now).unwrap();
            assert!(probe > now);
            run.clock.missed(probe);
            run.now = probe - run.start;
        }
        // Once the first ones were in vain, it waits longer.
        assert!(run.now > SECOND * 60, "{:?}", run.now);
    }

    #[test]
    fn a_slow_network_is_asked_rarely() {
        let mut run = Run::new();
        while run.now < SECOND * 600 {
            run.step(&|_| MS, &|_| Some(MS * 400));
        }
        assert!(!run.clock.timeline().unwrap().is_settled());
        assert!(run.probes <= 130, "{} probes", run.probes);
    }
}
