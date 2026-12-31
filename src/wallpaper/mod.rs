//! A second kind of picture, apart from the scenes: an endless flight through
//! layers of glowing particles.
//!
//! Every layer is a pattern from `orbits`. It begins as a point in the middle and
//! grows until it has passed the viewer; then it starts over with a new pattern.

mod change;
mod orbits;
mod settings;

use std::f32::consts::TAU;
use std::time::Duration;

pub use crate::visual::Glyph as Cell;
use crate::visual::{
    BANDS, Backdrop, Clock, Dice, Film, Light, Signals, Sound, Style, Terminal, quick,
};
use change::Transition;
use orbits::{Gene, Rule};
use settings::Parts;
pub use settings::{Kind, Knob, SPECS, Settings, looks};

/// The size of a layer when it appears and when it is gone, where 1 fills the
/// screen.
const FAR: f32 = 0.035;
const NEAR: f32 = 5.0;
/// Seconds from there to there at the usual speed.
const FLIGHT: f32 = 16.0;
/// Parts of the way on which a layer appears and disappears.
const DAWN: f32 = 0.16;
const DUSK: f32 = 0.2;
/// Particles per dot at most, within one layer.
const CROWD: f32 = 0.16;

struct Layer {
    /// How far it has come, from 0.0 to 1.0.
    way: f32,
    /// Orbit after orbit, all of the same length.
    points: Vec<(f32, f32)>,
    /// Its place among all the layers there have been.
    number: usize,
    /// How long its inner particles have run ahead.
    swirl: f32,
}

/// One wallpaper that flies.
struct Act {
    settings: Settings,
    /// How it came, and seconds since then.
    change: Transition,
    age: f32,
    layers: Vec<Layer>,
    gene: Option<Gene>,
    rule: Rule,
    /// Seconds since the pattern changed.
    since: f32,
    count: usize,
    dice: Dice,
    turn: f32,
    hue: f32,
    /// The sound after smoothing.
    bands: [f32; BANDS],
    bass: f32,
    level: f32,
    beat: f32,
    film: Film,
}

impl Act {
    fn new(settings: Settings, seed: u32, change: Transition) -> Self {
        Self {
            settings,
            change,
            age: 0.0,
            layers: Vec::new(),
            gene: None,
            rule: Rule::Hopalong,
            since: 0.0,
            count: 0,
            dice: Dice::new(seed),
            turn: 0.0,
            hue: 0.0,
            bands: [0.0; BANDS],
            bass: 0.0,
            level: 0.0,
            beat: 0.0,
            film: Film::new(),
        }
    }

    /// New numbers, or another formula. They arrive with the next layers.
    fn renew(&mut self) {
        let choice = self.settings.get(Knob::Pattern) as usize;
        self.rule = match choice.checked_sub(1) {
            Some(rule) => Rule::ALL[rule % Rule::ALL.len()],
            None => {
                let others = Rule::ALL.into_iter().filter(|rule| *rule != self.rule);
                let others: Vec<Rule> = others.collect();
                others[self.dice.below(others.len())]
            }
        };
        self.gene = Some(Gene::random(self.rule, &mut self.dice));
        self.since = 0.0;
    }

    fn fill(&mut self) {
        let settings = &self.settings;
        let layers = settings.get(Knob::Layers).max(1) as usize;
        let groups = settings.get(Knob::Orbits).max(1) as usize;
        let copies = settings.copies().max(1) * if settings.copies() > 0 { 2 } else { 1 };
        // Mirrored particles count, so that symmetry does not cost more.
        let each = settings.get(Knob::Particles) as usize / (layers * groups * copies);
        let each = each.max(12);
        if self.layers.len() != layers {
            // Evenly on their way, whatever was there.
            let old = self.layers.len();
            self.layers.truncate(layers);
            for n in old..layers {
                self.count += 1;
                self.layers.push(Layer {
                    way: 0.0,
                    points: Vec::new(),
                    number: self.count + n,
                    swirl: 0.0,
                });
            }
            let first = self.layers.first().map_or(0.0, |layer| layer.way);
            for (n, layer) in self.layers.iter_mut().enumerate() {
                layer.way = (first + n as f32 / layers as f32).fract();
            }
        }
        if self.gene.is_none() {
            self.renew();
        }
        let Some(gene) = self.gene else { return };
        for layer in &mut self.layers {
            if layer.points.len() != groups * each {
                layer.points = gene.draw(groups, each, &mut self.dice);
            }
        }
    }

    fn listen(&mut self, sound: &Sound, dt: f32) {
        // From at once to about half a second.
        let slow = self.settings.share(Knob::Smoothing);
        let near = 1.0 - (-dt / (0.002 + 0.5 * slow * slow)).exp();
        let all = self.settings.share(Knob::Reactivity);
        let part = |knob| all * self.settings.share(knob);
        for (band, now) in self.bands.iter_mut().zip(sound.bands) {
            *band += ((now * part(Knob::Notes)).min(2.0) - *band) * near;
        }
        self.bass += ((sound.bass * part(Knob::Bass)).min(2.0) - self.bass) * near;
        self.level += ((sound.level * part(Knob::Speed)).min(2.0) - self.level) * near;
        self.beat += ((sound.beat * part(Knob::Beat)).min(2.0) - self.beat) * near;
    }

    fn fly(&mut self, dt: f32) {
        let settings = &self.settings;
        let (shape, screen) = (settings.share(Knob::Shape), settings.share(Knob::Screen));
        let speed =
            settings.share(Knob::Zoom) * (0.7 + screen * (1.6 * self.level + 1.1 * self.beat));
        let back = settings.get(Knob::Direction) == 1;
        let step = dt / FLIGHT * speed * if back { -1.0 } else { 1.0 };
        let around = settings.share(Knob::Rotation) * dt * (0.25 + 0.5 * shape * self.level);
        self.turn = (self.turn + around).rem_euclid(TAU);
        let drift = settings.get(Knob::HueDrift) as f32 / 360.0 * dt;
        self.hue = (self.hue + drift).fract();
        let swirl = settings.share(Knob::Swirl) * dt * (0.25 + 0.6 * shape * self.level);
        self.since += dt;
        if self.since > settings.get(Knob::Every) as f32 {
            self.renew();
        }
        let Some(gene) = self.gene else { return };
        let groups = self.settings.get(Knob::Orbits).max(1) as usize;
        for layer in &mut self.layers {
            layer.way += step;
            layer.swirl += swirl;
            if !(0.0..1.0).contains(&layer.way) {
                layer.way = layer.way.rem_euclid(1.0);
                layer.swirl = 0.0;
                self.count += 1;
                layer.number = self.count;
                let each = layer.points.len() / groups;
                layer.points = gene.draw(groups, each, &mut self.dice);
            }
        }
    }

    /// Moves on and lets its light fall on its film.
    fn fly_on(&mut self, dt: f32, sound: &Sound, width: usize, height: usize) {
        self.age += dt;
        self.fill();
        self.listen(sound, dt);
        self.fly(dt);
        let trails = self.settings.share(Knob::Trails);
        let stay = if trails > 0.0 {
            trails.powf(dt * 20.0)
        } else {
            0.0
        };
        self.film.few = self.settings.is_on(Knob::Colors);
        self.film.start(self.style(), width, height, stay);
        if width * height > 0 {
            self.shine(width, height);
        }
    }

    fn glow(&self) -> f32 {
        let pulse = self.settings.share(Knob::Screen) * (0.6 * self.bass + 0.4 * self.beat);
        self.settings.share(Knob::Glow) * (1.0 + pulse)
    }

    fn style(&self) -> Style {
        match self.settings.get(Knob::Style) {
            0 => Style::Dots,
            1 => Style::Blocks,
            _ => Style::Ascii,
        }
    }

    /// Adds the light of all particles.
    fn shine(&mut self, columns: usize, rows: usize) {
        let (across, down) = self.style().dots();
        let (width, height) = (columns * across, rows * down);
        let lights = self.film.light_mut();
        let settings = &self.settings;
        // The largest circle that fits. Characters are twice as high as wide.
        let radius = (columns as f32).min(rows as f32 * 2.0) / 2.0;
        // A bit more than fits, because the corners want to be filled as well.
        let (shape, screen) = (settings.share(Knob::Shape), settings.share(Knob::Screen));
        let swell =
            settings.share(Knob::Spread) * (1.0 + shape * (0.16 * self.bass + 0.1 * self.beat));
        let scale = (
            radius * across as f32 * swell,
            radius / 2.0 * down as f32 * swell,
        );
        let middle = (
            width as f32 * (0.5 + settings.share(Knob::CenterX)),
            height as f32 * (0.5 - settings.share(Knob::CenterY)),
        );
        // The corner that is farthest from the middle. Nothing beyond it is seen,
        // however it is turned, so nothing more is worked out for it.
        let reach = |middle: f32, length: f32, scale: f32| {
            middle.abs().max((length - middle).abs()) / scale.max(0.01)
        };
        let corner =
            reach(middle.0, width as f32, scale.0).hypot(reach(middle.1, height as f32, scale.1));
        // Light fades here, so that nothing is cut off at the edge of the window.
        let edge = settings.share(Knob::Edge);
        let zone = (width as f32 * edge / 2.0, height as f32 * edge / 2.0);
        let copies = settings.copies();
        let turns = Copy::all(copies);
        let groups = settings.get(Knob::Orbits).max(1) as usize;
        let hue = self.hue + settings.get(Knob::Hue) as f32 / 360.0;
        let range = settings.get(Knob::HueRange) as f32 / 360.0;
        let saturation = settings.share(Knob::Saturation);
        let bright = settings.share(Knob::Brightness) * (1.0 + 0.5 * screen * self.beat);
        let thick = settings.get(Knob::Size) as f32;
        let detail = settings.get(Knob::Detail) as usize + 1;
        for layer in &self.layers {
            let size = FAR * (NEAR / FAR).powf(layer.way);
            let fade = (layer.way / DAWN).min((1.0 - layer.way) / DUSK).min(1.0);
            // Each layer is turned against the one before it.
            let turn = self.turn + layer.number as f32 * 0.35;
            // Dots are few on small styles, so near particles stay modest there.
            let grown = thick + (layer.way * 1.5 - 0.8).max(0.0) * across as f32 / 2.0;
            let grown = (grown.round() as isize).clamp(1, 6);
            let each = (layer.points.len() / groups).max(1);
            // A small, far pattern has no room for all of them. The rest join it
            // as it grows, so the middle keeps its lines and does not burn out.
            let room = std::f32::consts::PI * scale.0 * scale.1 * size * size * CROWD;
            let shown = (room / (groups * (copies * 2).max(1)) as f32).max(5.0) as usize;
            let shown = (shown.min(each) / detail).max(5);
            for (group, points) in layer.points.chunks(each).enumerate() {
                // Low notes for the first orbit, high ones for the last. The
                // highest bands hardly ever sound.
                let band = group * (BANDS * 4 / 5) / groups;
                let near = &self.bands[band..(band + 3).min(BANDS)];
                let note = near.iter().copied().fold(0.0, f32::max);
                let place = group as f32 / groups as f32 + layer.number as f32 * 0.13;
                // There and back, so that no two neighbours differ too much.
                let place = 1.0 - (place.fract() * 2.0 - 1.0).abs();
                let color = neon(hue + range * (place - 0.5), saturation);
                let strength = bright * (0.42 + 0.95 * shape * note);
                let full = color.map(|part| part * strength);
                for (n, (x, y)) in points.iter().take(shown).enumerate() {
                    let far = quick::length(*x, *y);
                    if far * size > corner {
                        continue;
                    }
                    // One after another, or a whole layer would appear at once.
                    let turn_of = (n as f32 * 0.618_034).fract();
                    let own = (fade * 2.0 - turn_of).clamp(0.0, 1.0);
                    if own == 0.0 {
                        continue;
                    }
                    let angle = turn + layer.swirl * 2.0 / (0.4 + far);
                    let (sin, cos) = angle.sin_cos();
                    let at = ((x * cos - y * sin) * size, (x * sin + y * cos) * size);
                    for turn in &turns {
                        let (x, y) = turn.of(at);
                        let column = middle.0 + x * scale.0;
                        let row = middle.1 - y * scale.1;
                        // How far inside the window it is with all of its dots.
                        let half = (grown / 2) as f32;
                        let inside = |at: f32, length: usize, zone: f32| {
                            let left = at.min(length as f32 - at) - half;
                            (left / zone.max(0.01)).min(1.0)
                        };
                        let seen = inside(column, width, zone.0).min(inside(row, height, zone.1));
                        if seen.is_nan() || seen <= 0.0 {
                            continue;
                        }
                        let color = full.map(|part| part * own * seen);
                        let first = (
                            quick::floor(column) as isize - (grown - 1) / 2,
                            quick::floor(row) as isize - (grown - 1) / 2,
                        );
                        for dy in 0..grown {
                            for dx in 0..grown {
                                // Without its corners it looks round.
                                let edge = |d: isize| d == 0 || d == grown - 1;
                                if grown > 2 && edge(dx) && edge(dy) {
                                    continue;
                                }
                                let (column, row) = (first.0 + dx, first.1 + dy);
                                if column < 0 || row < 0 || column as usize >= width {
                                    continue;
                                }
                                let index = row as usize * width + column as usize;
                                if let Some(light) = lights.get_mut(index) {
                                    for (light, part) in light.iter_mut().zip(color) {
                                        // Bright, but never lost in white.
                                        *light = light
                                            .max(part)
                                            .max((*light + part * 0.15).min(1.1 * seen));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// How many wallpapers can be there at once, when one change follows another
/// before that has ended.
const ACTS: usize = 4;
/// How many wallpapers one can go back.
const REMEMBERED: usize = 32;

/// The wallpaper being shown, and when and how it gives way to the next.
pub struct Wallpaper {
    /// Of the present one. The mix changes them too.
    pub settings: Settings,
    pub terminal: Terminal,
    /// The last one is the present one. Those before it are on their way out.
    acts: Vec<Act>,
    /// Where their light is mixed.
    film: Film,
    clock: Clock,
    past: Vec<Parts>,
    dice: Dice,
}

impl Wallpaper {
    pub fn new(settings: Settings, seed: u32) -> Self {
        Self {
            acts: vec![Act::new(settings.clone(), seed, Transition::Fade)],
            settings,
            terminal: Terminal::default(),
            film: Film::new(),
            clock: Clock::default(),
            past: Vec::new(),
            dice: Dice::new(seed.wrapping_add(1)),
        }
    }

    /// The picture, row after row, and how wide it is.
    pub fn picture(&self) -> (&[Cell], usize) {
        match &self.acts[..] {
            [act] => act.film.picture(),
            _ => self.film.picture(),
        }
    }

    /// The formula of the present pattern.
    pub fn pattern(&self) -> &'static str {
        self.acts.last().map_or("", |act| act.rule.name())
    }

    /// Turns into what the settings say now, with a new pattern.
    pub fn change(&mut self) {
        self.clock.restart();
        let choice = self.settings.get(Knob::MixTransition) as usize;
        let change = Transition::pick(choice, &mut self.dice);
        let seed = (self.dice.roll() * 16_000_000.0) as u32;
        let mut act = Act::new(self.settings.clone(), seed, change);
        act.renew();
        self.acts.push(act);
        if self.acts.len() > ACTS {
            self.acts.remove(0);
        }
    }

    pub fn surprise(&mut self) {
        self.remember();
        self.settings.surprise(|| self.dice.roll());
        self.change();
    }

    fn remember(&mut self) {
        self.past.push(self.settings.parts());
        let extra = self.past.len().saturating_sub(REMEMBERED);
        self.past.drain(..extra);
    }

    /// The next one of the mix.
    pub fn next(&mut self) {
        let here = self.settings.parts();
        let looks = self.settings.mixed();
        let next = match self.settings.get(Knob::MixOrder) {
            2 => self.settings.random(|| self.dice.roll()),
            1 => {
                let place = looks.iter().position(|look| *look == here);
                looks[place.map_or(0, |place| (place + 1) % looks.len())]
            }
            _ => {
                let others: Vec<&Parts> = looks.iter().filter(|look| **look != here).collect();
                // Half of the others come before one that was just seen.
                let recent = &self.past[self.past.len().saturating_sub(others.len() / 2)..];
                let fresh = others.iter().filter(|look| !recent.contains(look));
                let fresh: Vec<&Parts> = fresh.copied().collect();
                match fresh.len() {
                    // The only one gets a new pattern.
                    0 => here,
                    count => *fresh[self.dice.below(count)],
                }
            }
        };
        self.remember();
        self.settings.set_parts(next);
        self.change();
    }

    /// The one before, also if it was random. Its pattern is a new one.
    pub fn back(&mut self) {
        if let Some(parts) = self.past.pop() {
            self.settings.set_parts(parts);
            self.change();
        }
    }

    /// Draws the next picture.
    pub fn advance(&mut self, dt: Duration, sound: &Sound, width: usize, height: usize) {
        // After a pause of the whole program nothing should jump.
        let dt = dt.as_secs_f32().min(0.1);
        let signals = Signals {
            every: self.settings.seconds(Knob::MixEvery),
            gap: self.settings.seconds(Knob::MixGap),
            quiet: self.settings.get(Knob::MixQuiet) as f32,
        };
        let ready = self.settings.is_on(Knob::Mix) && self.acts.len() == 1;
        if self.clock.is_due(dt, sound.loudness, signals, ready) {
            self.next();
        }

        let last = self.acts.len() - 1;
        for (n, act) in self.acts.iter_mut().enumerate() {
            // Those on their way out keep their look and follow everything else.
            let parts = act.settings.parts();
            act.settings = self.settings.clone();
            if n < last {
                act.settings.set_parts(parts);
            }
            act.fly_on(dt, sound, width, height);
        }
        let length = self.settings.seconds(Knob::MixDuration).max(0.1);
        // Whatever is before one that has fully arrived is not seen any more.
        let arrived = self.acts.iter().rposition(|act| act.age >= length);
        self.acts.drain(..arrived.unwrap_or(0));

        let backdrop = match self.settings.get(Knob::Background) {
            0 => Backdrop::Black,
            background => self.terminal.backdrop(background == 2),
        };
        if let [act] = &mut self.acts[..] {
            let glow = act.glow();
            return act.film.write(glow, backdrop);
        }
        let Some((first, others)) = self.acts.split_first() else {
            return;
        };
        let style = first.style();
        self.film.few = self.settings.is_on(Knob::Colors);
        self.film.start(style, width, height, 0.0);
        let light = self.film.light_mut();
        light.copy_from_slice(first.film.light());
        let mut glow = first.glow();
        for act in others {
            let part = act.age / length;
            act.change
                .mix(part, light, act.film.light(), width * style.dots().0);
            glow += (act.glow() - glow) * part.min(1.0);
        }
        self.film.write(glow, backdrop);
    }
}

/// How a copy of the pattern lies: turned, and every second one mirrored.
struct Copy {
    side: f32,
    sin: f32,
    cos: f32,
}

impl Copy {
    /// All of them, or only the pattern itself if there are to be none.
    fn all(copies: usize) -> Vec<Self> {
        let copy = |n: usize| {
            let (sin, cos) = ((n / 2) as f32 / copies.max(1) as f32 * TAU).sin_cos();
            let side = if n % 2 == 1 { -1.0 } else { 1.0 };
            Self { side, sin, cos }
        };
        (0..(copies * 2).max(1)).map(copy).collect()
    }

    fn of(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let y = y * self.side;
        (x * self.cos - y * self.sin, x * self.sin + y * self.cos)
    }
}

/// A pure colour. Blue tubes would look much darker than green ones, so they get
/// some of the others.
fn neon(hue: f32, saturation: f32) -> Light {
    let part = |shift: f32| {
        let away = ((hue + shift).rem_euclid(1.0) * 6.0 - 3.0).abs() - 1.0;
        away.clamp(0.0, 1.0)
    };
    let color = [part(0.0), part(2.0 / 3.0), part(1.0 / 3.0)];
    let seen = 0.3 * color[0] + 0.6 * color[1] + 0.1 * color[2];
    let white = (0.32 - seen).max(0.0) * 0.9;
    color.map(|part| {
        let part = part + (1.0 - part) * white;
        1.0 + (part - 1.0) * saturation
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual::brightest;

    #[test]
    fn light_fades_before_the_edge_and_nothing_is_cut_off() {
        for name in looks() {
            for style in ["dots", "blocks", "ascii"] {
                let mut settings = Settings::default();
                // Large and off the middle, with every reason to spill over.
                for (key, value) in [
                    ("look", *name),
                    ("style", style),
                    ("edge", "60"),
                    ("spread", "250"),
                    ("dot-size", "4"),
                    ("center-x", "30"),
                ] {
                    assert!(settings.set(key, value));
                }
                let mut wallpaper = Wallpaper::new(settings, 5);
                let mut sound = Sound::default();
                (sound.bands, sound.bass, sound.level) = ([0.8; BANDS], 0.8, 0.5);
                for _ in 0..300 {
                    wallpaper.advance(Duration::from_millis(33), &sound, 80, 24);
                    let (across, down) = wallpaper.acts[0].style().dots();
                    let (width, height) = (80 * across, 24 * down);
                    let (mut border, mut most) = (0.0f32, 0.0f32);
                    for (n, light) in wallpaper.acts[0].film.light().iter().enumerate() {
                        let (column, row) = (n % width, n / width);
                        most = most.max(brightest(*light));
                        if column == 0 || row == 0 || column == width - 1 || row == height - 1 {
                            border = border.max(brightest(*light));
                        }
                    }
                    assert!(
                        border < 0.35 && most > 0.8,
                        "{name} {style} {border} {most}"
                    );
                }
            }
        }
    }
}
