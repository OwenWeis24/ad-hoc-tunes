//! Everything about the wallpaper that can be set, in one table that the panel,
//! the file and the command line follow.

use std::time::Duration;

use super::change::TRANSITIONS;
use super::orbits::Rule;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
    Look,
    Pattern,
    Every,
    Particles,
    Layers,
    Orbits,
    Symmetry,
    Direction,
    Zoom,
    Rotation,
    Swirl,
    Spread,
    CenterX,
    CenterY,
    Edge,
    Trails,
    Hue,
    HueRange,
    HueDrift,
    Saturation,
    Brightness,
    Glow,
    Reactivity,
    Shape,
    Screen,
    Notes,
    Bass,
    Beat,
    Speed,
    Smoothing,
    Style,
    Size,
    Render,
    Frames,
    Detail,
    Colors,
    Background,
    Mix,
    MixEvery,
    MixGap,
    MixQuiet,
    MixOrder,
    MixTransition,
    MixDuration,
    /// One for each look, in their order, whether the mix shows it.
    InNeon,
    InMandala,
    InNebula,
    InWarp,
    InLattice,
    InCalm,
    InCustom,
}

const COUNT: usize = Knob::InCustom as usize + 1;

pub enum Kind {
    /// A number, with what stands behind it.
    Number(&'static str),
    Choice(&'static [&'static str]),
    /// In tenths. 0 means off.
    Seconds,
}

pub struct Spec {
    pub knob: Knob,
    /// Its name in the file and on the command line.
    pub key: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    /// Stands above it in the panel, for the first one of a group.
    pub heading: Option<&'static str>,
    pub kind: Kind,
    pub min: i32,
    pub max: i32,
    step: i32,
    default: i32,
}

/// The last one stands for everything that none of the others is.
const LOOKS: [&str; 7] = [
    "neon", "mandala", "nebula", "warp", "lattice", "calm", "custom",
];
const CUSTOM: i32 = LOOKS.len() as i32 - 1;
/// Its name in the file.
const OWN: &str = "custom-look";
/// What a look sets.
const PARTS: [Knob; 15] = [
    Knob::Pattern,
    Knob::Particles,
    Knob::Layers,
    Knob::Orbits,
    Knob::Symmetry,
    Knob::Direction,
    Knob::Zoom,
    Knob::Rotation,
    Knob::Swirl,
    Knob::Trails,
    Knob::Hue,
    Knob::HueRange,
    Knob::HueDrift,
    Knob::Saturation,
    Knob::Glow,
];
/// What makes one wallpaper: a value for each of these.
pub type Parts = [i32; PARTS.len()];
const PRESETS: [Parts; LOOKS.len() - 1] = [
    [0, 36_000, 6, 6, 0, 0, 100, 20, 25, 45, 250, 170, 2, 95, 130],
    [0, 30_000, 6, 5, 5, 0, 80, 30, 15, 35, 260, 160, 2, 100, 130],
    [5, 30_000, 5, 6, 0, 0, 50, 15, 30, 60, 250, 150, 3, 85, 160],
    [2, 9_000, 9, 8, 0, 0, 200, 10, 0, 80, 200, 140, 4, 90, 90],
    [1, 20_000, 6, 8, 3, 1, 70, -20, 0, 20, 160, 160, 4, 100, 80],
    [6, 18_000, 5, 4, 2, 0, 35, 10, 15, 50, 200, 100, 1, 80, 120],
];

const PATTERNS: [&str; Rule::ALL.len() + 1] = [
    "surprise",
    Rule::ALL[0].name(),
    Rule::ALL[1].name(),
    Rule::ALL[2].name(),
    Rule::ALL[3].name(),
    Rule::ALL[4].name(),
    Rule::ALL[5].name(),
    Rule::ALL[6].name(),
];
const SYMMETRIES: [&str; 9] = ["off", "2", "3", "4", "5", "6", "8", "10", "12"];
const DIRECTIONS: [&str; 2] = ["into it", "out of it"];
const STYLES: [&str; 3] = ["dots", "blocks", "ascii"];
/// As in the visualizer. The last one stands for everything that none of the
/// others is.
const RENDERS: [&str; 5] = [
    "balanced",
    "quality",
    "performance",
    "lightweight",
    "custom",
];
const FREE: i32 = RENDERS.len() as i32 - 1;
/// What they set, and to what.
const LOADS: [Knob; 3] = [Knob::Frames, Knob::Detail, Knob::Colors];
const MODES: [[i32; LOADS.len()]; RENDERS.len() - 1] =
    [[30, 0, 0], [60, 0, 0], [60, 1, 1], [15, 1, 1]];
const SWITCH: [&str; 2] = ["off", "on"];
const ORDERS: [&str; 3] = ["shuffle", "in order", "random"];
const BACKGROUNDS: [&str; 3] = ["black", "terminal", "blend"];

const fn choice(
    knob: Knob,
    key: &'static str,
    label: &'static str,
    names: &'static [&'static str],
    about: &'static str,
) -> Spec {
    Spec {
        knob,
        key,
        label,
        about,
        heading: None,
        kind: Kind::Choice(names),
        min: 0,
        max: names.len() as i32 - 1,
        step: 1,
        default: 0,
    }
}

/// `range` is the least, the most, one step and the usual value.
const fn number(
    knob: Knob,
    key: &'static str,
    label: &'static str,
    unit: &'static str,
    range: [i32; 4],
    about: &'static str,
) -> Spec {
    Spec {
        knob,
        key,
        label,
        about,
        heading: None,
        kind: Kind::Number(unit),
        min: range[0],
        max: range[1],
        step: range[2],
        default: range[3],
    }
}

const fn seconds(
    knob: Knob,
    key: &'static str,
    label: &'static str,
    range: [i32; 4],
    about: &'static str,
) -> Spec {
    let mut spec = number(knob, key, label, "", range, about);
    spec.kind = Kind::Seconds;
    spec
}

/// Whether a look is in the mix. It is, usually.
const fn member(knob: Knob, key: &'static str, label: &'static str) -> Spec {
    let mut spec = choice(knob, key, label, &SWITCH, "whether the mix shows this look");
    spec.default = 1;
    spec
}

impl Spec {
    const fn under(mut self, heading: &'static str) -> Self {
        self.heading = Some(heading);
        self
    }
}

pub const SPECS: [Spec; COUNT] = [
    choice(
        Knob::Look,
        "look",
        "Look",
        &LOOKS,
        "sets most of what is below at once",
    ),
    choice(
        Knob::Pattern,
        "pattern",
        "Pattern",
        &PATTERNS,
        "the formula that the particles follow; surprise takes another one each time",
    )
    .under("Pattern"),
    number(
        Knob::Every,
        "new-pattern",
        "New one every",
        " s",
        [5, 120, 5, 15],
        "how often the formula gets new numbers; it flows in from the far end",
    ),
    number(
        Knob::Particles,
        "particles",
        "Particles",
        "",
        [1000, 60_000, 1000, 36_000],
        "all together; more look richer and take more work",
    ),
    number(
        Knob::Layers,
        "layers",
        "Layers",
        "",
        [2, 14, 1, 6],
        "how many patterns fly behind each other",
    ),
    number(
        Knob::Orbits,
        "orbits",
        "Orbits",
        "",
        [1, 12, 1, 6],
        "per layer; each has a colour and a part of the notes",
    ),
    choice(
        Knob::Symmetry,
        "symmetry",
        "Symmetry",
        &SYMMETRIES,
        "mirrors it around the middle, like a kaleidoscope",
    ),
    choice(
        Knob::Direction,
        "direction",
        "Direction",
        &DIRECTIONS,
        "fly into the middle or back out of it",
    )
    .under("Movement"),
    number(
        Knob::Zoom,
        "zoom",
        "Zoom speed",
        "%",
        [0, 300, 10, 100],
        "0 stands still",
    ),
    number(
        Knob::Rotation,
        "rotation",
        "Rotation",
        "%",
        [-200, 200, 10, 20],
        "below 0 it turns the other way",
    ),
    number(
        Knob::Swirl,
        "swirl",
        "Swirl",
        "%",
        [0, 200, 5, 25],
        "particles near the middle of a pattern run around it faster",
    ),
    number(
        Knob::Spread,
        "spread",
        "Size",
        "%",
        [40, 250, 10, 100],
        "how large the patterns are",
    ),
    number(
        Knob::CenterX,
        "center-x",
        "Centre across",
        "%",
        [-50, 50, 5, 0],
        "where the middle of the zoom is",
    ),
    number(
        Knob::CenterY,
        "center-y",
        "Centre height",
        "%",
        [-50, 50, 5, 0],
        "where the middle of the zoom is",
    ),
    number(
        Knob::Edge,
        "edge",
        "Edge fade",
        "%",
        [0, 60, 5, 15],
        "particles go out before they reach the edge of the window",
    ),
    number(
        Knob::Trails,
        "trails",
        "Trails",
        "%",
        [0, 95, 5, 45],
        "how long the light of a particle stays",
    ),
    number(
        Knob::Hue,
        "hue",
        "Hue",
        "°",
        [0, 350, 10, 250],
        "0 red, 120 green, 240 blue, 300 magenta",
    )
    .under("Colour"),
    number(
        Knob::HueRange,
        "hue-range",
        "Hue range",
        "°",
        [0, 360, 10, 170],
        "how different the colours are; 0 is a single one",
    ),
    number(
        Knob::HueDrift,
        "hue-drift",
        "Hue drift",
        "°/s",
        [0, 60, 1, 2],
        "how fast the colours wander",
    ),
    number(
        Knob::Saturation,
        "saturation",
        "Saturation",
        "%",
        [0, 100, 5, 95],
        "0 is white light",
    ),
    number(
        Knob::Brightness,
        "brightness",
        "Brightness",
        "%",
        [20, 200, 10, 100],
        "of the particles",
    ),
    number(
        Knob::Glow,
        "glow",
        "Neon glow",
        "%",
        [0, 200, 10, 130],
        "light around the particles; 0 is the least work for the terminal",
    ),
    number(
        Knob::Reactivity,
        "reactivity",
        "All",
        "%",
        [0, 200, 10, 100],
        "everything below together",
    )
    .under("Reactivity to sound"),
    number(
        Knob::Shape,
        "shape",
        "Shape",
        "%",
        [0, 300, 10, 100],
        "how much the patterns swell, turn and light up; 0 leaves them alone",
    ),
    number(
        Knob::Screen,
        "screen",
        "Screen",
        "%",
        [0, 300, 10, 100],
        "how much the zoom, the flash and the glow of the whole screen follow",
    ),
    number(
        Knob::Notes,
        "notes",
        "Notes",
        "%",
        [0, 200, 10, 100],
        "each orbit shines with its own notes",
    ),
    number(
        Knob::Bass,
        "bass",
        "Bass",
        "%",
        [0, 200, 10, 100],
        "low notes swell the patterns and the glow",
    ),
    number(
        Knob::Beat,
        "beat",
        "Beat",
        "%",
        [0, 200, 10, 100],
        "every beat pushes the zoom and flashes",
    ),
    number(
        Knob::Speed,
        "speed",
        "Speed",
        "%",
        [0, 200, 10, 100],
        "louder music flies faster",
    ),
    number(
        Knob::Smoothing,
        "smoothing",
        "Smoothing",
        "%",
        [0, 95, 5, 30],
        "0 follows the sound at once, more is calmer",
    ),
    choice(
        Knob::Style,
        "style",
        "Style",
        &STYLES,
        "dots are the finest, blocks the softest, ascii the most retro",
    )
    .under("Drawing"),
    number(
        Knob::Size,
        "dot-size",
        "Particle size",
        "",
        [1, 4, 1, 1],
        "near ones are larger anyway",
    ),
    choice(
        Knob::Render,
        "render",
        "Render mode",
        &RENDERS,
        "quality: smoothest. performance: smooth, with less to draw. lightweight: for a slow computer or SSH",
    ),
    number(
        Knob::Frames,
        "frame-rate",
        "  Frame rate",
        " fps",
        [10, 60, 5, 30],
        "this matters most for the load",
    ),
    choice(
        Knob::Detail,
        "detail",
        "  Detail",
        &["full", "half", "third", "quarter"],
        "how many of the particles are drawn",
    ),
    choice(
        Knob::Colors,
        "colors",
        "  Colours",
        &["full", "few"],
        "fewer means less to send to the terminal",
    ),
    choice(
        Knob::Background,
        "background",
        "Background",
        &BACKGROUNDS,
        "terminal: yours, nothing is painted. blend: yours, with the glow mixed into its colour",
    ),
    choice(
        Knob::Mix,
        "mix",
        "Mix",
        &SWITCH,
        "one wallpaper turns into the next by itself",
    )
    .under("Mix"),
    seconds(
        Knob::MixEvery,
        "every",
        "Change after",
        [0, 6000, 50, 300],
        "time with one wallpaper",
    ),
    seconds(
        Knob::MixGap,
        "gap",
        "Change on gap of",
        [0, 50, 1, 5],
        "silence this long, as between songs, brings the next one",
    ),
    number(
        Knob::MixQuiet,
        "gap-below",
        "Gap is below",
        " dB",
        [-60, -10, 5, -40],
        "how much quieter than the music a gap is; nearer to 0 finds more gaps",
    ),
    choice(
        Knob::MixOrder,
        "order",
        "Order",
        &ORDERS,
        "random: every next wallpaper is a new one that nobody has seen",
    ),
    choice(
        Knob::MixTransition,
        "transition",
        "Transition",
        &TRANSITIONS,
        "how one turns into the next; both keep flying",
    ),
    seconds(
        Knob::MixDuration,
        "transition-time",
        "Transition time",
        [2, 100, 2, 30],
        "how long that takes",
    ),
    member(Knob::InNeon, "mix-neon", "Neon").under("Looks in the mix"),
    member(Knob::InMandala, "mix-mandala", "Mandala"),
    member(Knob::InNebula, "mix-nebula", "Nebula"),
    member(Knob::InWarp, "mix-warp", "Warp"),
    member(Knob::InLattice, "mix-lattice", "Lattice"),
    member(Knob::InCalm, "mix-calm", "Calm"),
    member(Knob::InCustom, "mix-custom", "Custom, your own"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    values: [i32; COUNT],
    /// The last look that the user made, which `custom` stands for.
    own: Option<Parts>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            values: std::array::from_fn(|n| SPECS[n].default),
            own: None,
        }
    }
}

impl Settings {
    /// What makes the present wallpaper.
    pub fn parts(&self) -> Parts {
        PARTS.map(|part| self.get(part))
    }

    /// Shows another wallpaper and leaves the user's own look alone.
    pub fn set_parts(&mut self, parts: Parts) {
        for (part, value) in PARTS.into_iter().zip(parts) {
            self.values[part as usize] = value;
        }
        let look = PRESETS.iter().position(|preset| *preset == parts);
        self.values[Knob::Look as usize] = look.map_or(CUSTOM, |look| look as i32);
    }

    /// The looks that the mix may show. Never none.
    pub fn mixed(&self) -> Vec<Parts> {
        let own = self.own.iter();
        let all = PRESETS.iter().chain(own).copied();
        let first = Knob::InNeon as usize;
        let chosen = all.enumerate().filter(|(n, _)| self.values[first + n] != 0);
        let chosen: Vec<Parts> = chosen.map(|(_, parts)| parts).collect();
        if chosen.is_empty() {
            PRESETS.to_vec()
        } else {
            chosen
        }
    }

    /// The setting that says whether the present look is in the mix.
    pub fn membership(&self) -> Knob {
        SPECS[Knob::InNeon as usize + self.get(Knob::Look) as usize].knob
    }

    pub fn is_on(&self, knob: Knob) -> bool {
        self.get(knob) != 0
    }

    pub fn seconds(&self, knob: Knob) -> f32 {
        self.get(knob) as f32 / 10.0
    }

    pub fn get(&self, knob: Knob) -> i32 {
        self.values[knob as usize]
    }

    /// Per cent as a share of 1.
    pub fn share(&self, knob: Knob) -> f32 {
        self.get(knob) as f32 / 100.0
    }

    pub fn copies(&self) -> usize {
        SYMMETRIES[self.get(Knob::Symmetry) as usize]
            .parse()
            .unwrap_or(0)
    }

    pub fn frame_time(&self) -> Duration {
        Duration::from_secs(1) / self.get(Knob::Frames).max(1) as u32
    }

    /// Moves by some steps. Numbers stop at their ends, except hues, and choices
    /// begin again.
    pub fn adjust(&mut self, knob: Knob, steps: i32) {
        let spec = &SPECS[knob as usize];
        let value = self.get(knob) + steps * spec.step;
        let around = matches!(spec.kind, Kind::Choice(_)) || knob == Knob::Hue;
        let mut value = if around {
            spec.min + (value - spec.min).rem_euclid(spec.max - spec.min + spec.step)
        } else {
            value.clamp(spec.min, spec.max)
        };
        if knob == Knob::Look && value == CUSTOM && self.own.is_none() {
            // There is none yet.
            value = if steps < 0 { CUSTOM - 1 } else { 0 };
        }
        if knob == Knob::Render && value == FREE {
            value = if steps < 0 { FREE - 1 } else { 0 };
        }
        self.values[knob as usize] = value;
        self.match_all(knob);
    }

    /// Keeps what stands for several settings in step with them.
    fn match_all(&mut self, changed: Knob) {
        self.match_look(changed);
        if changed == Knob::Render {
            if let Some(mode) = MODES.get(self.get(Knob::Render) as usize) {
                for (load, value) in LOADS.into_iter().zip(mode) {
                    self.values[load as usize] = *value;
                }
            }
        } else if LOADS.contains(&changed) {
            let now = LOADS.map(|load| self.get(load));
            let mode = MODES.iter().position(|mode| *mode == now);
            self.values[Knob::Render as usize] = mode.map_or(FREE, |mode| mode as i32);
        }
    }

    /// Keeps the look and what it stands for in step.
    fn match_look(&mut self, changed: Knob) {
        if changed == Knob::Look {
            let look = self.get(Knob::Look) as usize;
            if let Some(parts) = PRESETS.get(look).copied().or(self.own) {
                self.set_parts(parts);
            }
        } else if PARTS.contains(&changed) {
            let parts = self.parts();
            self.set_parts(parts);
            if self.get(Knob::Look) == CUSTOM {
                self.own = Some(parts);
            }
        }
    }

    pub fn reset(&mut self, knob: Knob) {
        self.values[knob as usize] = SPECS[knob as usize].default;
        self.match_all(knob);
    }

    /// Something new from every pattern, movement and colour. The rest is a matter
    /// of taste and of the computer, so it stays.
    pub fn random(&self, mut roll: impl FnMut() -> f32) -> Parts {
        let mut parts = self.parts();
        for (knob, value) in PARTS.into_iter().zip(&mut parts) {
            // The number of particles is a question of the computer too.
            if knob != Knob::Particles {
                let spec = &SPECS[knob as usize];
                let (low, high) = match knob {
                    Knob::Zoom => (40, 200),
                    Knob::Rotation => (-80, 80),
                    Knob::Swirl => (0, 80),
                    Knob::Trails => (0, 85),
                    Knob::HueDrift => (0, 25),
                    Knob::Saturation => (75, 100),
                    Knob::Glow => (50, 180),
                    _ => (spec.min, spec.max),
                };
                let steps = (high - low) / spec.step + 1;
                let step = ((roll() * steps as f32) as i32).min(steps - 1);
                *value = low + step * spec.step;
            }
        }
        parts
    }

    /// The same as the user's own look.
    pub fn surprise(&mut self, roll: impl FnMut() -> f32) {
        let parts = self.random(roll);
        self.set_parts(parts);
        self.own = Some(parts);
    }

    /// Sets a value from text as it stands in the file. False if it is not valid.
    pub fn set(&mut self, key: &str, text: &str) -> bool {
        let Some(spec) = SPECS.iter().find(|spec| spec.key == key) else {
            return false;
        };
        let value = match spec.kind {
            Kind::Choice(names) => names
                .iter()
                .position(|name| *name == text)
                .map(|n| n as i32),
            Kind::Number(_) => text.parse().ok(),
            Kind::Seconds if text == "off" => Some(0),
            Kind::Seconds => text
                .parse()
                .ok()
                .map(|seconds: f32| (seconds * 10.0).round() as i32),
        };
        let Some(value) = value.filter(|value| (spec.min..=spec.max).contains(value)) else {
            return false;
        };
        self.values[spec.knob as usize] = value;
        self.match_all(spec.knob);
        true
    }

    /// As in the file.
    fn write(&self, spec: &Spec) -> String {
        let value = self.get(spec.knob);
        match spec.kind {
            Kind::Choice(names) => names[value as usize % names.len()].into(),
            Kind::Number(_) => value.to_string(),
            Kind::Seconds if value == 0 => "off".into(),
            Kind::Seconds => (value as f32 / 10.0).to_string(),
        }
    }

    /// The value as people read it.
    pub fn show(&self, knob: Knob) -> String {
        let spec = &SPECS[knob as usize];
        match spec.kind {
            Kind::Choice(_) => self.write(spec),
            Kind::Seconds if self.get(knob) == 0 => "off".into(),
            Kind::Seconds => format!("{} s", self.write(spec)),
            Kind::Number(unit) => format!("{}{unit}", self.get(knob)),
        }
    }

    /// Where the value is between its ends, for something that is a slider.
    pub fn slider(&self, knob: Knob) -> Option<f32> {
        let spec = &SPECS[knob as usize];
        let part = self.get(knob) - spec.min;
        (!matches!(spec.kind, Kind::Choice(_))).then(|| part as f32 / (spec.max - spec.min) as f32)
    }

    fn set_own(&mut self, text: &str) -> bool {
        let values: Option<Vec<i32>> = text.split_whitespace().map(|v| v.parse().ok()).collect();
        let parts = values.and_then(|values| Parts::try_from(values).ok());
        let parts = parts.filter(|parts| {
            PARTS.iter().zip(parts).all(|(part, value)| {
                let spec = &SPECS[*part as usize];
                (spec.min..=spec.max).contains(value)
            })
        });
        self.own = parts.or(self.own);
        parts.is_some()
    }

    pub fn to_text(&self) -> String {
        let mut text = String::from("# Settings of the ad-hoc-tunes wallpaper.\n");
        for spec in &SPECS {
            text += &format!("{} = {}\n", spec.key, self.write(spec));
        }
        if let Some(own) = &self.own {
            let own: Vec<String> = own.iter().map(i32::to_string).collect();
            text += &format!("{OWN} = {}\n", own.join(" "));
        }
        text
    }

    /// Reads what `to_text` wrote, and returns the lines that make no sense.
    pub fn from_text(text: &str) -> (Self, Vec<String>) {
        let mut this = Self::default();
        let mut wrong = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let valid = line
                .split_once('=')
                .is_some_and(|(key, value)| match key.trim() {
                    OWN => this.set_own(value),
                    key => this.set(key, value.trim()),
                });
            if !valid {
                wrong.push(line.to_owned());
            }
        }
        (this, wrong)
    }
}

/// The names of the looks that can be chosen.
pub fn looks() -> &'static [&'static str] {
    &LOOKS[..LOOKS.len() - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_in_order_and_every_value_survives_the_file() {
        for (index, spec) in SPECS.iter().enumerate() {
            assert_eq!(spec.knob as usize, index, "{}", spec.key);
            assert!(
                (spec.min..=spec.max).contains(&spec.default),
                "{}",
                spec.key
            );
        }
        let mut dice = crate::visual::Dice::new(5);
        for _ in 0..50 {
            let mut settings = Settings::default();
            settings.surprise(|| dice.roll());
            settings.adjust(Knob::Style, 1);
            assert_eq!(Settings::from_text(&settings.to_text()), (settings, vec![]));
        }
        let (settings, wrong) = Settings::from_text("zoom = 50\nzoom = 9999\nfoo = 1\nbar\n");
        assert_eq!((settings.get(Knob::Zoom), wrong.len()), (50, 3));
    }

    #[test]
    fn a_render_mode_sets_the_load_and_leaves_the_look_alone() {
        let mut settings = Settings::default();
        let look = settings.parts();
        for (name, load) in RENDERS.iter().zip(MODES) {
            assert!(settings.set("render", name));
            assert_eq!(LOADS.map(|load| settings.get(load)), load);
            assert_eq!(settings.parts(), look);
            assert_eq!(Settings::from_text(&settings.to_text()).0, settings);
        }
        settings.adjust(Knob::Frames, 1);
        assert_eq!(settings.show(Knob::Render), "custom");
        settings.adjust(Knob::Render, 1);
        assert_eq!(settings.show(Knob::Render), "balanced");
        settings.adjust(Knob::Render, -1);
        assert_eq!(settings.show(Knob::Render), "lightweight");
    }

    #[test]
    fn a_look_sets_its_parts_and_changing_one_makes_it_custom() {
        let mut settings = Settings::default();
        // What it begins with is the first look.
        settings.match_look(Knob::Zoom);
        assert_eq!(settings.show(Knob::Look), "neon");
        for name in looks() {
            assert!(settings.set("look", name));
            assert_eq!(settings.show(Knob::Look), *name);
            for (part, value) in PARTS
                .into_iter()
                .zip(PRESETS[settings.get(Knob::Look) as usize])
            {
                let spec = &SPECS[part as usize];
                assert_eq!(settings.get(part), value);
                assert!(
                    (spec.min..=spec.max).contains(&value),
                    "{name} {}",
                    spec.key
                );
            }
        }
        settings.adjust(Knob::Zoom, 1);
        assert_eq!(settings.show(Knob::Look), "custom");
        // It is kept while other looks are shown.
        let own = settings.parts();
        settings.adjust(Knob::Look, 1);
        assert_eq!(settings.show(Knob::Look), "neon");
        settings.adjust(Knob::Look, -1);
        assert_eq!(
            (settings.show(Knob::Look), settings.parts()),
            ("custom".into(), own)
        );
        settings.adjust(Knob::Look, -1);
        assert_eq!(settings.show(Knob::Look), "calm");
        assert_eq!(settings.mixed().last(), Some(&own));
        assert_eq!(
            Settings::from_text(&settings.to_text()),
            (settings.clone(), vec![])
        );
        // A random one of the mix does not replace it either.
        let mut dice = crate::visual::Dice::new(3);
        settings.set_parts(settings.random(|| dice.roll()));
        assert_eq!(settings.mixed().last(), Some(&own));
        settings.set("hue", "350");
        settings.adjust(Knob::Hue, 1);
        assert_eq!(settings.get(Knob::Hue), 0);
    }
}
