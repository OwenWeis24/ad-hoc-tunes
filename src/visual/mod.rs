//! Pictures that move with sound, made of ASCII characters or of glowing dots.
//!
//! A `Scene` draws on a `Canvas`; `Show` runs one scene at a time. Nothing here
//! knows about terminals or where the sound comes from.

mod canvas;
mod ear;
mod fields;
mod flight;
mod four;
mod motion;
mod neon;
mod palette;
mod physics;
pub(crate) mod quick;
mod settings;
mod shapes;
mod transition;
mod waves;

use std::collections::hash_map::RandomState;
use std::f64::consts::TAU;
use std::hash::BuildHasher;
use std::time::{Duration, Instant};

pub use canvas::{Canvas, Cell};
pub use ear::{BANDS, Ear, Sound};
use flight::Flight;
#[cfg(test)]
pub(crate) use neon::brightest;
pub(crate) use neon::{Backdrop, Film, Light, Style};
pub use neon::{Glyph, Terminal};
pub use palette::Palette;
pub use settings::{Knob, SPECS, Settings};
pub use transition::Transition;
pub(crate) use transition::noise;
use transition::{Morph, blend};

/// What a scene can go by in one picture.
pub struct Tick<'a> {
    pub sound: &'a Sound,
    /// Seconds since the last picture.
    pub dt: f32,
    /// Seconds that the scene has been shown.
    pub time: f64,
    /// Like `time`, but slow in silence and fast in loud music.
    pub flow: f64,
    /// Scenes that calculate every cell may do so for every nth one only.
    pub stride: usize,
}

impl Tick<'_> {
    /// An angle that grows by `rate` per second of `flow`. Exact even after days.
    pub fn turn(&self, rate: f64) -> f32 {
        (self.flow * rate).rem_euclid(TAU) as f32
    }

    /// Which of `count` things has its turn, if each is shown for `seconds`.
    pub fn turn_of(&self, count: usize, seconds: f64) -> usize {
        (self.time / seconds) as usize % count.max(1)
    }
}

pub trait Scene: Send {
    /// The canvas is empty at the start of every picture.
    fn draw(&mut self, canvas: &mut Canvas, tick: &Tick<'_>);
}

pub struct Entry {
    /// Typed on the command line, so without spaces.
    pub name: &'static str,
    pub about: &'static str,
    make: fn() -> Box<dyn Scene>,
}

/// Every scene, in the order of the mix.
pub const SCENES: [Entry; 25] = [
    Entry {
        name: "donut",
        about: "a torus whose skin is the spectrum",
        make: || Box::<shapes::Donut>::default(),
    },
    Entry {
        name: "tesseract",
        about: "a cube in four dimensions, turning through itself",
        make: || Box::new(four::Polytope::tesseract()),
    },
    Entry {
        name: "mandelbrot",
        about: "an endless dive into the Mandelbrot set",
        make: || Box::new(fields::Mandelbrot),
    },
    Entry {
        name: "ridges",
        about: "the spectrum as a mountain range that scrolls away",
        make: || Box::<motion::Ridges>::default(),
    },
    Entry {
        name: "hopf",
        about: "linked circles that fill the 4D sphere (Hopf fibration)",
        make: || Box::new(four::Hopf),
    },
    Entry {
        name: "knot",
        about: "torus knots, one after another",
        make: || Box::<shapes::Knot>::default(),
    },
    Entry {
        name: "tunnel",
        about: "a flight through a warped tube",
        make: || Box::new(fields::Tunnel),
    },
    Entry {
        name: "attractor",
        about: "sparks in strange attractors: Lorenz, Aizawa, Thomas, Halvorsen",
        make: || Box::<motion::Attractor>::default(),
    },
    Entry {
        name: "600-cell",
        about: "a 4D solid of 600 tetrahedra",
        make: || Box::new(four::Polytope::cell_600()),
    },
    Entry {
        name: "julia",
        about: "Julia sets that change shape with the bass",
        make: || Box::new(fields::Julia),
    },
    Entry {
        name: "scope",
        about: "the sound wave plotted against itself in 3D",
        make: || Box::<motion::Scope>::default(),
    },
    Entry {
        name: "sponge",
        about: "a Menger sponge: no volume, endless surface",
        make: || Box::new(fields::Sponge),
    },
    Entry {
        name: "fire",
        about: "flames fed by the spectrum",
        make: || Box::<motion::Fire>::default(),
    },
    Entry {
        name: "klein",
        about: "a Klein bottle, which has no inside",
        make: || Box::<shapes::Klein>::default(),
    },
    Entry {
        name: "sunflower",
        about: "seeds at the golden angle, slowly unwinding",
        make: || Box::new(motion::Sunflower),
    },
    Entry {
        name: "life",
        about: "Conway's Game of Life; every beat drops new cells",
        make: || Box::<motion::Life>::default(),
    },
    Entry {
        name: "24-cell",
        about: "the 4D solid that has no 3D relative",
        make: || Box::new(four::Polytope::cell_24()),
    },
    Entry {
        name: "surf",
        about: "a breaking wave at sunset, and someone who rides it",
        make: || Box::new(waves::Surf),
    },
    Entry {
        name: "black-hole",
        about: "light bent around a black hole and its glowing disc",
        make: || Box::<physics::BlackHole>::default(),
    },
    Entry {
        name: "chladni",
        about: "sand that draws the sound on a humming plate",
        make: || Box::<waves::Chladni>::default(),
    },
    Entry {
        name: "galaxies",
        about: "two galaxies that tear at each other's stars",
        make: || Box::<physics::Galaxies>::default(),
    },
    Entry {
        name: "ocean",
        about: "the sea under the moon; low notes raise the swell",
        make: || Box::<waves::Ocean>::default(),
    },
    Entry {
        name: "pendulums",
        about: "double pendulums that start alike and end in chaos",
        make: || Box::<physics::Pendulums>::default(),
    },
    Entry {
        name: "hydrogen",
        about: "where the electron of an atom may be, orbital by orbital",
        make: || Box::<physics::Hydrogen>::default(),
    },
    Entry {
        name: "gyroid",
        about: "minimal surfaces that part space into two mazes",
        make: || Box::new(fields::Gyroid),
    },
];

/// Calculating a picture should leave time to show it at 30 per second.
/// The same for fine pictures, which take longer to show as well.
const SLOW_FINE: Duration = Duration::from_millis(8);
const QUICK_FINE: Duration = Duration::from_millis(2);
const SLOW: Duration = Duration::from_millis(20);
const QUICK: Duration = Duration::from_millis(4);
const COARSEST: usize = 4;
/// Even with many gaps, a scene can be seen for this many seconds.
const SHORTEST: f32 = 3.0;
/// So much must be heard between two gaps, in seconds.
const BETWEEN_GAPS: f32 = 1.0;
/// How many scenes back one can go.
const REMEMBERED: usize = 50;
/// How many changes can be under way at once. Each one costs another scene.
const CHANGES: usize = 2;

/// Columns and rows.
type Size = (usize, usize);

/// One scene with its own clocks and picture.
struct Stage {
    index: usize,
    scene: Box<dyn Scene>,
    canvas: Canvas,
    time: f64,
    flow: f64,
    stride: usize,
}

impl Stage {
    fn new(index: usize) -> Self {
        let index = index % SCENES.len();
        Self {
            index,
            scene: (SCENES[index].make)(),
            canvas: Canvas::new(0, 0),
            time: 0.0,
            flow: 0.0,
            stride: 1,
        }
    }

    fn draw(&mut self, dt: f32, sound: &Sound, settings: &Settings, width: usize, height: usize) {
        let sound = &settings.tune(sound, self.index);
        // Only the scene has another clock: the mix and its changes keep the real one.
        let dt = dt * settings.pace(self.index);
        self.time += f64::from(dt);
        self.flow += f64::from(dt * (0.35 + 1.3 * sound.level + 0.8 * sound.rush));
        self.canvas.sparse = settings.get(Knob::Detail, 0) != 0;
        self.canvas.set_tall(settings.tall());
        self.canvas.clear(width, height);
        if width == 0 || height == 0 {
            return;
        }
        let finest = settings.get(Knob::Detail, 0) as usize + 1;
        self.stride = self.stride.max(finest);
        let start = Instant::now();
        let tick = Tick {
            sound,
            dt,
            time: self.time,
            flow: self.flow,
            stride: self.stride,
        };
        self.scene.draw(&mut self.canvas, &tick);
        let took = start.elapsed();
        let (slow, quick) = if self.canvas.is_fine() {
            (SLOW_FINE, QUICK_FINE)
        } else {
            (SLOW, QUICK)
        };
        if took > slow {
            self.stride = (self.stride + 1).min(COARSEST);
        } else if took < quick {
            self.stride = (self.stride - 1).max(finest);
        }
    }
}

/// A scene, and the change that leads to it while that is under way.
struct Layer {
    stage: Stage,
    change: Option<Box<Change>>,
    /// The picture during a change.
    canvas: Canvas,
}

struct Change {
    /// Goes on moving. It can be in the middle of a change itself, if the next
    /// one was asked for before that ended.
    old: Layer,
    style: Transition,
    /// Seconds since it began.
    time: f32,
    /// Made from the first pictures of both.
    morph: Option<Morph>,
}

impl Layer {
    fn new(index: usize) -> Self {
        Self {
            stage: Stage::new(index),
            change: None,
            canvas: Canvas::new(0, 0),
        }
    }

    fn picture(&self) -> &Canvas {
        match self.change {
            Some(_) => &self.canvas,
            None => &self.stage.canvas,
        }
    }

    /// Ends the changes that began before the latest few.
    fn forget(&mut self, keep: usize) {
        match (keep, &mut self.change) {
            (0, change) => *change = None,
            (_, Some(change)) => change.old.forget(keep - 1),
            (_, None) => {}
        }
    }

    fn draw(&mut self, dt: f32, sound: &Sound, settings: &Settings, size: Size, dice: &mut Dice) {
        let (width, height) = size;
        self.stage.draw(dt, sound, settings, width, height);
        let length = settings.seconds(Knob::Duration).max(0.05);
        let Some(change) = &mut self.change else {
            return;
        };
        change.time += dt;
        let before = change.old.picture();
        // The old picture does not fit into a window of another size.
        if change.time >= length || (before.width(), before.height()) != size || width * height == 0
        {
            self.change = None;
            return;
        }
        change.old.draw(dt, sound, settings, size, dice);
        let (old, new) = (change.old.picture(), &self.stage.canvas);
        let part = change.time / length;
        self.canvas.set_tall(settings.tall());
        self.canvas.clear(width, height);
        if change.style == Transition::Morph {
            let morph = change.morph.get_or_insert_with(|| Morph::new(old, new));
            morph.draw(&mut self.canvas, part, old, new);
        } else {
            blend(change.style, part, old, new, &mut self.canvas, dice);
        }
    }
}

/// The scene being shown, and when and how it gives way to the next.
pub struct Show {
    layer: Layer,
    pub settings: Settings,
    pub terminal: Terminal,
    film: Film,
    flight: Flight,
    past: Vec<usize>,
    dice: Dice,
    clock: Clock,
}

impl Show {
    pub fn new(index: usize, settings: Settings) -> Self {
        Self {
            layer: Layer::new(index),
            settings,
            terminal: Terminal::default(),
            film: Film::new(),
            flight: Flight::default(),
            past: Vec::new(),
            dice: Dice::new(RandomState::new().hash_one(0) as u32),
            clock: Clock::default(),
        }
    }

    pub fn find(name: &str) -> Option<usize> {
        SCENES
            .iter()
            .position(|entry| entry.name == name.to_lowercase())
    }

    /// The picture as light, with the characters in a row, if it is shown so.
    pub fn art(&self) -> Option<(&[Glyph], usize)> {
        self.settings.is_art().then(|| self.film.picture())
    }

    /// The picture in plain characters, or with a cell for every dot of `art`.
    pub fn canvas(&self) -> &Canvas {
        self.layer.picture()
    }

    /// The scene, or the one that is coming, as an index into `SCENES`.
    pub fn scene(&self) -> usize {
        self.layer.stage.index
    }

    pub fn entry(&self) -> &'static Entry {
        &SCENES[self.layer.stage.index]
    }

    /// The next scene: of the mix if that is on, and else of all.
    pub fn next(&mut self) {
        let here = self.layer.stage.index;
        let mixing = self.settings.is_on(Knob::Mix, 0);
        let choice = if mixing {
            self.settings.mixed()
        } else {
            (0..SCENES.len()).collect()
        };
        let others: Vec<usize> = choice.into_iter().filter(|n| *n != here).collect();
        let next = if mixing && !self.settings.is_on(Knob::Order, 0) {
            // Half of the others come before one that was just seen.
            let recent = self.past.iter().rev().take(others.len() / 2);
            let recent: Vec<usize> = recent.copied().collect();
            let fresh: Vec<&usize> = others.iter().filter(|n| !recent.contains(n)).collect();
            match fresh.len() {
                0 => None,
                count => Some(fresh[self.dice.below(count)]),
            }
        } else {
            others.iter().find(|n| **n > here).or(others.first())
        };
        if let Some(next) = next.copied() {
            self.past.push(here);
            let extra = self.past.len().saturating_sub(REMEMBERED);
            self.past.drain(..extra);
            self.go(next);
        }
    }

    /// The scene shown before, or the one before it in the list. The mix never
    /// goes back to a scene that is not part of it.
    pub fn back(&mut self) {
        let here = self.layer.stage.index;
        let choice = if self.settings.is_on(Knob::Mix, 0) {
            self.settings.mixed()
        } else {
            (0..SCENES.len()).collect()
        };
        while let Some(to) = self.past.pop() {
            if to != here && choice.contains(&to) {
                return self.go(to);
            }
        }
        let mut others = choice.iter().rev().filter(|n| **n != here);
        let before = others.clone().find(|n| **n < here).or(others.next());
        if let Some(to) = before {
            self.go(*to);
        }
    }

    /// A certain scene.
    pub fn show(&mut self, index: usize) {
        if index != self.layer.stage.index {
            self.past.push(self.layer.stage.index);
            self.go(index);
        }
    }

    fn go(&mut self, index: usize) {
        self.clock.restart();
        let old = std::mem::replace(&mut self.layer, Layer::new(index));
        let style = self.settings.transition().settle(&mut self.dice);
        if style != Transition::Cut {
            self.layer.change = Some(Box::new(Change {
                old,
                style,
                time: 0.0,
                morph: None,
            }));
            self.layer.forget(CHANGES);
        }
    }

    /// Follows the clock and the gaps in the sound.
    fn mix(&mut self, dt: f32, sound: &Sound) {
        let signals = Signals {
            every: self.settings.seconds(Knob::Every),
            gap: self.settings.seconds(Knob::Gap),
            quiet: self.settings.get(Knob::Quiet, 0) as f32,
        };
        let ready = self.settings.is_on(Knob::Mix, 0) && self.layer.change.is_none();
        if self.clock.is_due(dt, sound.loudness, signals, ready) {
            self.next();
        }
    }

    /// Draws the next picture.
    pub fn advance(&mut self, dt: Duration, sound: &Sound, width: usize, height: usize) {
        // After a pause of the whole program nothing should jump.
        let dt = dt.as_secs_f32().min(0.1);
        self.mix(dt, sound);

        let (settings, dice) = (&self.settings, &mut self.dice);
        let style = settings.style();
        let (across, down) = style.dots();
        let dots = (width * across, height * down);
        self.layer.draw(dt, sound, settings, dots, dice);
        if settings.is_art() {
            self.shine(dt, sound, width, height);
        }
    }

    /// Draws the picture again, as light.
    fn shine(&mut self, dt: f32, sound: &Sound, width: usize, height: usize) {
        let settings = &self.settings;
        let share = |knob| settings.get(knob, 0) as f32 / 100.0;
        let sound = settings.tune(sound, self.layer.stage.index);
        let trails = share(Knob::Trails);
        let stay = if trails > 0.0 {
            trails.powf(dt * 20.0)
        } else {
            0.0
        };
        let style = settings.style();
        self.film.few = settings.get(Knob::Colors, 0) != 0;
        self.film.start(style, width, height, stay);
        let (canvas, palette) = (self.layer.picture(), settings.palette());
        let copies = settings.get(Knob::ZoomLayers, 0).max(1) as usize;
        match settings.get(Knob::Zoom, 0) {
            _ if width * height == 0 => {}
            0 => self.flight.still(canvas, palette, style, &mut self.film),
            direction => {
                let speed = share(Knob::ZoomSpeed) * (0.7 + 1.6 * sound.level + 1.1 * sound.rush);
                let speed = speed * settings.pace(self.layer.stage.index);
                let speed = if direction == 1 { speed } else { -speed };
                let turn = share(Knob::ZoomTurn) * (0.25 + 0.5 * sound.level);
                self.flight.go(dt, speed, copies, turn);
                self.flight.draw(canvas, palette, copies, &mut self.film);
            }
        }
        let glow = share(Knob::Glow) * (1.0 + 0.6 * sound.bass + 0.4 * sound.beat);
        let backdrop = match settings.get(Knob::Paper, 0) {
            2 => Backdrop::Black,
            paper => self.terminal.backdrop(paper == 0),
        };
        self.film.write(glow, backdrop);
    }
}

/// When a mix goes on. 0 for `every` or `gap` means never.
#[derive(Clone, Copy)]
pub(crate) struct Signals {
    /// Seconds with one picture.
    pub every: f32,
    /// Seconds of silence that count as a gap.
    pub gap: f32,
    /// How loud silence may be, in decibels.
    pub quiet: f32,
}

#[derive(Default)]
pub(crate) struct Clock {
    /// Seconds since the last change began.
    since: f32,
    /// Seconds of silence up to now, and of sound since the last gap.
    quiet: f32,
    heard: f32,
}

impl Clock {
    pub fn restart(&mut self) {
        self.since = 0.0;
    }

    /// Whether it is time for the next picture. Never if the mix is not `ready`.
    pub fn is_due(&mut self, dt: f32, loudness: f32, signals: Signals, ready: bool) -> bool {
        self.since += dt;
        if loudness > 10f32.powf(signals.quiet / 20.0) {
            self.quiet = 0.0;
            self.heard += dt;
        } else {
            self.quiet += dt;
        }
        if !ready {
            return false;
        }
        let is_gap = signals.gap > 0.0
            && self.quiet >= signals.gap
            && self.heard >= BETWEEN_GAPS
            && self.since >= SHORTEST;
        if is_gap {
            // Only once, however long the silence lasts.
            self.heard = 0.0;
        }
        is_gap || (signals.every > 0.0 && self.since >= signals.every)
    }
}

/// A small source of random numbers. Good enough for sparks.
pub(crate) struct Dice(u32);

impl Dice {
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    /// From 0.0 up to, but not including, 1.0.
    pub fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }

    pub fn below(&mut self, count: usize) -> usize {
        ((self.roll() * count as f32) as usize).min(count.saturating_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{Frame, Spectrum};
    use crate::domain::SampleRate;

    fn ear(loudness: f32) -> Ear {
        let mut ear = Ear::new();
        let frames: Vec<Frame> = (0..Spectrum::FRAMES)
            .map(|n| {
                let n = n as f32;
                Frame {
                    left: loudness * ((n * 0.01).sin() + (n * 0.13).sin()) / 2.0,
                    right: loudness * ((n * 0.01).sin() + (n * 0.7).cos()) / 2.0,
                }
            })
            .collect();
        for _ in 0..20 {
            ear.hear(&frames, SampleRate::CD, 0.03);
        }
        ear
    }

    #[test]
    fn every_scene_draws_plain_ascii_that_moves_at_any_size() {
        let (loud, silent) = (ear(0.8), ear(0.0));
        for (index, entry) in SCENES.iter().enumerate() {
            for (width, height) in [(1, 1), (3, 40), (200, 2), (100, 40)] {
                let mut show = Show::new(index, Settings::default());
                let mut pictures = Vec::new();
                for n in 0..60 {
                    let sound = if n % 20 < 10 {
                        &loud.sound
                    } else {
                        &silent.sound
                    };
                    show.advance(Duration::from_millis(33), sound, width, height);
                    let text: String = show.canvas().cells().iter().map(Cell::symbol).collect();
                    assert!(text.bytes().all(|b| (b' '..=b'~').contains(&b)), "{text}");
                    assert_eq!(text.len(), width * height);
                    pictures.push(text);
                }
                if width == 100 {
                    let name = entry.name;
                    let ink = pictures[45].chars().filter(|c| *c != ' ').count();
                    assert!(ink > 60, "{name} is almost empty: {ink}");
                    assert_ne!(pictures[40], pictures[59], "{name} stands still");
                }
            }
        }
    }

    #[test]
    fn a_new_size_in_the_middle_of_a_scene_is_no_problem() {
        let loud = ear(0.8);
        for index in 0..SCENES.len() {
            let mut show = Show::new(index, Settings::default());
            for size in [80, 10, 0, 120, 1, 50] {
                for _ in 0..3 {
                    show.advance(Duration::from_millis(33), &loud.sound, size, size / 2);
                }
            }
        }
    }

    const FRAME: Duration = Duration::from_millis(50);

    fn mixing(change: impl Fn(&mut Settings)) -> Show {
        let mut settings = Settings::default();
        settings.adjust(Knob::Mix, 0, 1, false);
        assert!(settings.set(Knob::Order, 0, "in order"));
        change(&mut settings);
        Show::new(0, settings)
    }

    /// The scenes shown over some seconds, for a loudness at each time.
    fn watch(show: &mut Show, seconds: f32, loudness: impl Fn(f32) -> f32) -> Vec<usize> {
        let mut seen = vec![show.scene()];
        for n in 0..(seconds * 20.0) as usize {
            let sound = Sound {
                loudness: loudness(n as f32 / 20.0),
                ..Sound::default()
            };
            show.advance(FRAME, &sound, 4, 2);
            if seen.last() != Some(&show.scene()) {
                seen.push(show.scene());
            }
        }
        seen
    }

    #[test]
    fn the_mix_changes_after_the_time_that_was_set() {
        let mut show = mixing(|s| assert!(s.set(Knob::Every, 0, "10")));
        assert_eq!(watch(&mut show, 35.0, |_| 1.0), [0, 1, 2, 3]);
        let mut show = mixing(|s| assert!(s.set(Knob::Every, 0, "off")));
        assert_eq!(watch(&mut show, 100.0, |_| 1.0), [0]);
        let mut show = Show::new(0, Settings::default());
        assert_eq!(watch(&mut show, 100.0, |_| 1.0), [0]);
    }

    #[test]
    fn the_mix_changes_once_for_every_gap_that_is_long_enough() {
        // A gap of a second after 10 s, a short one after 20 s, silence from 30 s.
        let song = |t: f32| match t {
            10.0..11.0 | 20.0..20.3 | 30.0.. => 0.002,
            _ => 0.7,
        };
        let only_gaps = |s: &mut Settings| assert!(s.set(Knob::Every, 0, "off"));
        assert_eq!(watch(&mut mixing(only_gaps), 90.0, song), [0, 1, 2]);
        let mut show = mixing(|s| {
            only_gaps(s);
            assert!(s.set(Knob::Gap, 0, "0.2"));
        });
        assert_eq!(watch(&mut show, 90.0, song), [0, 1, 2, 3]);
        let mut show = mixing(|s| {
            only_gaps(s);
            assert!(s.set(Knob::Gap, 0, "off"));
        });
        assert_eq!(watch(&mut show, 90.0, song), [0]);
        // -60 dB is stricter than this gap is quiet.
        let mut show = mixing(|s| {
            only_gaps(s);
            assert!(s.set(Knob::Quiet, 0, "-60"));
        });
        assert_eq!(watch(&mut show, 90.0, song), [0]);
    }

    #[test]
    fn the_mix_keeps_to_the_chosen_scenes_in_either_order() {
        for order in ["in order", "shuffle"] {
            let mut show = mixing(|s| {
                assert!(s.set(Knob::Every, 0, "5") && s.set(Knob::Order, 0, order));
                for scene in (0..SCENES.len()).filter(|n| ![0, 4, 9].contains(n)) {
                    s.adjust(Knob::InMix, scene, -1, false);
                }
            });
            let seen = watch(&mut show, 200.0, |_| 1.0);
            assert!(seen.len() > 30, "{seen:?}");
            assert!([0, 4, 9].iter().all(|n| seen.contains(n)), "{seen:?}");
            assert!(seen.iter().all(|n| [0, 4, 9].contains(n)), "{seen:?}");
        }
    }

    #[test]
    fn skipping_by_hand_keeps_the_mix_on_and_to_its_scenes() {
        let chosen = [3, 5, 9];
        for order in ["in order", "shuffle"] {
            let mut show = mixing(|s| {
                assert!(s.set(Knob::Order, 0, order) && s.set(Knob::Every, 0, "10"));
                for scene in (0..SCENES.len()).filter(|n| !chosen.contains(n)) {
                    s.adjust(Knob::InMix, scene, -1, false);
                }
            });
            // It began with a scene that is not chosen, which is no way back.
            for _ in 0..8 {
                show.back();
                assert!(chosen.contains(&show.scene()), "{}", show.scene());
            }
            for _ in 0..8 {
                let before = show.scene();
                show.next();
                assert!(chosen.contains(&show.scene()) && show.scene() != before);
            }
            assert!(show.settings.is_on(Knob::Mix, 0));
            // The full time begins again, and then it goes on by itself.
            let skipped = show.scene();
            for tenth in 0..115 {
                show.advance(Duration::from_millis(100), &Sound::default(), 20, 8);
                assert!(tenth > 90 || show.scene() == skipped);
            }
            assert_ne!(show.scene(), skipped);
        }
    }

    #[test]
    fn a_change_begins_and_ends_without_a_jump_even_during_another() {
        let sound = ear(0.8).sound;
        for style in &Transition::ALL[..5] {
            let mut show = Show::new(0, Settings::default());
            assert!(show.settings.set(Knob::Transition, 0, style.name()));
            let mut last: Vec<Cell> = Vec::new();
            let mut before = 0.0f32;
            for n in 0..150 {
                // The second one comes in the middle of the first.
                if n == 20 || n == 44 {
                    show.next();
                }
                show.advance(FRAME, &sound, 80, 30);
                show.layer.stage.stride = 1;
                let cells = show.canvas().cells();
                let ink = cells.iter().filter(|cell| cell.symbol() != ' ').count();
                let moved = last.iter().zip(cells);
                let moved: f32 = moved.map(|(a, b)| (a.light - b.light).abs()).sum();
                let moved = moved / ink.max(1) as f32;
                // A change may be fast, but it has to get there step by step.
                assert!(
                    n < 5 || moved < before + 0.2,
                    "{style:?} {n}: {before} {moved}"
                );
                before = moved;
                last = cells.to_vec();
            }
        }
    }

    #[test]
    fn by_hand_one_can_go_on_and_back_even_during_a_change() {
        let mut show = Show::new(0, Settings::default());
        let sound = Sound::default();
        let picture = |show: &mut Show| show.advance(FRAME, &sound, 40, 12);
        for _ in 0..4 {
            picture(&mut show);
            show.next();
        }
        assert_eq!(show.scene(), 4);
        for _ in 0..3 {
            picture(&mut show);
            show.back();
        }
        assert_eq!(show.scene(), 1);
        show.back();
        show.back();
        assert_eq!(show.scene(), SCENES.len() - 1);
        show.next();
        assert_eq!(show.scene(), 0);
        for (index, entry) in SCENES.iter().enumerate() {
            assert_eq!(Show::find(entry.name), Some(index));
        }
    }

    #[test]
    fn every_transition_is_ascii_copes_with_resizing_and_ends() {
        let loud = ear(0.8);
        for style in Transition::ALL {
            let mut settings = Settings::default();
            assert!(settings.set(Knob::Transition, 0, style.name()));
            let mut show = Show::new(0, settings);
            for size in [60, 60, 60, 20, 0, 60, 60] {
                show.next();
                for n in 0..12 {
                    let size = if n < 9 { size } else { size / 2 };
                    show.advance(FRAME, &loud.sound, size, size / 3);
                    let text: String = show.canvas().cells().iter().map(Cell::symbol).collect();
                    assert_eq!(text.len(), size * (size / 3));
                    assert!(text.bytes().all(|b| (b' '..=b'~').contains(&b)));
                }
            }
            for _ in 0..40 {
                show.advance(FRAME, &loud.sound, 60, 20);
            }
            assert!(show.layer.change.is_none());
        }
    }

    #[test]
    fn every_scene_obeys_the_reactivity_sliders() {
        let (loud, silent) = (ear(0.8), Sound::default());
        let run = |index, sound: &Sound, knob: Knob, steps| {
            let mut settings = Settings::default();
            settings.adjust(knob, index, steps, false);
            let mut show = Show::new(index, settings);
            let mut text = String::new();
            for n in 0..70 {
                let mut sound = sound.clone();
                sound.hit = sound.beat > 0.0 && n % 15 == 0;
                // A slow test machine must not change the picture.
                show.layer.stage.stride = 1;
                show.advance(FRAME, &sound, 70, 24);
                for cell in show.canvas().cells() {
                    text.push(cell.symbol());
                    // The colour counts too.
                    text.push(char::from(b'a' + (cell.light.clamp(0.0, 1.0) * 20.0) as u8));
                }
            }
            text
        };
        let mut sound = loud.sound.clone();
        sound.beat = 0.5;
        sound.rush = 0.5;
        let mut idle = Vec::new();
        for (index, entry) in SCENES.iter().enumerate() {
            let calm = run(index, &silent, Knob::All, 0);
            assert!(
                run(index, &sound, Knob::All, -10) == calm,
                "{}: all",
                entry.name
            );
            assert!(
                run(index, &sound, Knob::Scene, -10) == calm,
                "{}: own",
                entry.name
            );
            let usual = run(index, &sound, Knob::All, 0);
            assert!(usual != calm, "{} ignores sound", entry.name);
            for knob in [
                Knob::All,
                Knob::AllNotes,
                Knob::AllBass,
                Knob::AllBeat,
                Knob::AllSpeed,
                Knob::Notes,
                Knob::Bass,
                Knob::Beat,
                Knob::Speed,
            ] {
                if run(index, &sound, knob, 5) == usual {
                    idle.push(format!("{}: {knob:?}", entry.name));
                }
            }
        }
        assert!(idle.is_empty(), "without effect: {idle:?}");
    }

    /// Prints one picture of every scene: `cargo test --lib gallery -- --ignored --nocapture`.
    #[test]
    #[ignore = "for looking at"]
    fn gallery() {
        let loud = ear(0.8);
        for (index, entry) in SCENES.iter().enumerate() {
            let mut show = Show::new(index, Settings::default());
            let start = Instant::now();
            for _ in 0..150 {
                show.advance(Duration::from_millis(33), &loud.sound, 100, 34);
            }
            let each = start.elapsed() / 150;
            println!(
                "\n=== {} ({each:?} each, stride {})",
                entry.name, show.layer.stage.stride
            );
            for row in show.canvas().cells().chunks(100) {
                println!(
                    "{}",
                    row.iter().map(Cell::symbol).collect::<String>().trim_end()
                );
            }
        }
    }

    #[test]
    fn every_scene_can_be_slower_and_faster_and_the_two_speeds_multiply() {
        let time = |all: &str, own: &str, index: usize| {
            let mut settings = Settings::default();
            assert!(settings.set(Knob::AllPace, 0, all) && settings.set(Knob::Pace, index, own));
            let mut stage = Stage::new(index);
            for _ in 0..20 {
                stage.draw(0.05, &Sound::default(), &settings, 40, 12);
            }
            assert!(stage.canvas.cells().iter().any(|cell| cell.light > 0.0));
            (stage.time, stage.flow)
        };
        for index in 0..SCENES.len() {
            let usual = time("100", "100", index);
            for (all, own, times) in [("50", "100", 0.5), ("200", "200", 4.0), ("50", "200", 1.0)] {
                let now = time(all, own, index);
                assert!((now.0 - usual.0 * times).abs() < 1e-3);
                assert!((now.1 - usual.1 * times).abs() < 1e-3);
            }
            time("400", "400", index);
        }
    }
}
