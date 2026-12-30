//! The mathematics: simple rules that send a point from place to place. The
//! places, thousands of them, form the pattern.

use crate::visual::Dice;

/// A family of rules. The numbers of each are chosen at random.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// Barry Martin's "Hopalong", and three relatives.
    Hopalong,
    Crystal,
    Web,
    Waves,
    Clifford,
    DeJong,
    /// By Gumowski and Mira, who studied particles in accelerators.
    Mira,
}

impl Rule {
    pub const ALL: [Self; 7] = [
        Self::Hopalong,
        Self::Crystal,
        Self::Web,
        Self::Waves,
        Self::Clifford,
        Self::DeJong,
        Self::Mira,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Hopalong => "hopalong",
            Self::Crystal => "crystal",
            Self::Web => "web",
            Self::Waves => "waves",
            Self::Clifford => "clifford",
            Self::DeJong => "de jong",
            Self::Mira => "mira",
        }
    }
}

/// A rule with its numbers: one pattern.
#[derive(Clone, Copy, Debug)]
pub struct Gene {
    rule: Rule,
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
}

/// A point that is far off by then will not come back.
const ESCAPED: f64 = 1e6;
/// How many first places are left out, because they lead to the pattern.
const WARM_UP: usize = 40;

impl Gene {
    /// One that is known to be good.
    const SAFE: Self = Self {
        rule: Rule::Clifford,
        a: -1.4,
        b: 1.6,
        c: 1.0,
        d: 0.7,
        e: 0.0,
    };

    /// Many numbers lead to a few points or to nothing, so it tries.
    pub fn random(rule: Rule, dice: &mut Dice) -> Self {
        for _ in 0..24 {
            let gene = Self::roll(rule, dice);
            if gene.is_rich(dice) {
                return gene;
            }
        }
        Self::SAFE
    }

    fn roll(rule: Rule, dice: &mut Dice) -> Self {
        let mut between = |low: f64, high: f64| low + (high - low) * f64::from(dice.roll());
        let (a, b, c, d, e) = match rule {
            Rule::Clifford => (
                between(-2.0, 2.0),
                between(-2.0, 2.0),
                between(-1.5, 1.5),
                between(-1.5, 1.5),
                0.0,
            ),
            Rule::DeJong => (
                between(-2.7, 2.7),
                between(-2.7, 2.7),
                between(-2.7, 2.7),
                between(-2.7, 2.7),
                0.0,
            ),
            Rule::Mira => (between(-0.8, 0.8), between(0.985, 0.9995), 0.0, 0.0, 0.0),
            _ => (
                between(-30.0, 30.0),
                between(0.2, 1.8),
                between(5.0, 17.0),
                between(0.0, 10.0),
                between(0.0, 12.0),
            ),
        };
        Self {
            rule,
            a,
            b,
            c,
            d,
            e,
        }
    }

    fn step(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let Self { a, b, c, d, e, .. } = *self;
        let hop = |z: f64| {
            let side = if x == 0.0 { 0.0 } else { x.signum() };
            (y - side * z + e, a - x)
        };
        let root = (b * x - c).abs().sqrt();
        match self.rule {
            Rule::Hopalong => hop(d + root),
            Rule::Crystal => hop(d + root.sqrt()),
            Rule::Web => hop(d + (2.0 + root).ln()),
            Rule::Waves => hop(d + 3.0 * (b * x - c).sin()),
            Rule::Clifford => (
                (a * y).sin() + c * (a * x).cos(),
                (b * x).sin() + d * (b * y).cos(),
            ),
            Rule::DeJong => ((a * y).sin() - (b * x).cos(), (c * x).sin() - (d * y).cos()),
            Rule::Mira => {
                let bend = |x: f64| a * x + 2.0 * (1.0 - a) * x * x / (1.0 + x * x);
                let next = b * y + bend(x);
                (next, bend(next) - x)
            }
        }
    }

    /// Appends the places of one point that starts somewhere at random.
    fn follow(&self, count: usize, dice: &mut Dice, out: &mut Vec<(f32, f32)>) {
        let reach = match self.rule {
            Rule::Clifford | Rule::DeJong => 1.0,
            Rule::Mira => 12.0,
            _ => 30.0,
        };
        let mut start = || (f64::from(dice.roll()) - 0.5) * reach;
        let first = (start(), start());
        let mut at = first;
        for n in 0..count + WARM_UP {
            at = self.step(at);
            if !(at.0.abs() < ESCAPED && at.1.abs() < ESCAPED) {
                at = first;
            }
            if n >= WARM_UP {
                out.push((at.0 as f32, at.1 as f32));
            }
        }
    }

    /// Whether it fills enough of its frame to look like something.
    fn is_rich(&self, dice: &mut Dice) -> bool {
        const SIDE: usize = 24;
        let mut points = Vec::new();
        for _ in 0..3 {
            self.follow(700, dice, &mut points);
        }
        center(&mut points);
        let mut seen = [false; SIDE * SIDE];
        for (x, y) in points {
            let place = |part: f32| (((part + 1.0) / 2.0).clamp(0.0, 0.999) * SIDE as f32) as usize;
            seen[place(y) * SIDE + place(x)] = true;
        }
        seen.iter().filter(|seen| **seen).count() > SIDE * SIDE / 7
    }

    /// `groups` orbits of `each` places, one after another, around the origin and
    /// mostly within a distance of 1.
    pub fn draw(&self, groups: usize, each: usize, dice: &mut Dice) -> Vec<(f32, f32)> {
        let mut points = Vec::with_capacity(groups * each);
        for _ in 0..groups {
            self.follow(each, dice, &mut points);
        }
        center(&mut points);
        points
    }
}

/// Moves points around the origin and scales them, by their mean and spread, so
/// that a few far ones do not make all the others tiny.
fn center(points: &mut [(f32, f32)]) {
    let count = points.len().max(1) as f32;
    let sum = points
        .iter()
        .fold((0.0, 0.0), |sum, point| (sum.0 + point.0, sum.1 + point.1));
    let middle = (sum.0 / count, sum.1 / count);
    let spread = points.iter().fold((0.0, 0.0), |sum, (x, y)| {
        (
            sum.0 + (x - middle.0).powi(2),
            sum.1 + (y - middle.1).powi(2),
        )
    });
    let scale = |sum: f32| 1.0 / ((sum / count).sqrt() * 2.0).max(1e-4);
    let (wide, high) = (scale(spread.0), scale(spread.1));
    for (x, y) in points {
        *x = (*x - middle.0) * wide;
        *y = (*y - middle.1) * high;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_gives_rich_patterns_around_the_middle() {
        let mut dice = Dice::new(7);
        for rule in Rule::ALL {
            for _ in 0..12 {
                let gene = Gene::random(rule, &mut dice);
                assert_eq!(gene.rule, rule, "{rule:?} found nothing");
                let points = gene.draw(5, 300, &mut dice);
                assert_eq!(points.len(), 1500);
                assert!(points.iter().all(|(x, y)| x.is_finite() && y.is_finite()));
                let near = points.iter().filter(|(x, y)| x.hypot(*y) < 1.5).count();
                assert!(near > 1200, "{rule:?} {near}");
            }
        }
    }
}
