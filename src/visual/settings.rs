//! Everything about the visualizer that can be set. One table describes all of
//! it, and the panel, the file and the command line follow that table.

use std::time::Duration;

use super::neon::Style;
use super::{Palette, SCENES, Sound, Transition};

/// Something to set. Those from `InMix` on exist once for every scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
    Palette,
    Background,
    Delay,
    Render,
    Frames,
    Detail,
    Colors,
    /// From here to `ZoomTurn`: how scenes are shown as light.
    Style,
    Glow,
    Paper,
    Trails,
    Zoom,
    ZoomSpeed,
    ZoomLayers,
    ZoomTurn,
    Mix,
    Every,
    Gap,
    Quiet,
    Order,
    Transition,
    Duration,
    /// How fast all scenes move, whatever plays.
    AllPace,
    /// These five are for all scenes together.
    All,
    AllNotes,
    AllBass,
    AllBeat,
    AllSpeed,
    InMix,
    Pace,
    Scene,
    Notes,
    Bass,
    Beat,
    Speed,
}

const COMMON: usize = Knob::InMix as usize;
const PER_SCENE: usize = SPECS.len() - COMMON;

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Switch,
    Percent,
    PerSecond,
    /// Kept in tenths of a second. 0 can mean that it is off.
    Seconds {
        off: bool,
    },
    Decibels,
    Choice(fn(usize) -> Option<&'static str>),
}

pub struct Spec {
    pub knob: Knob,
    /// Its name in the file.
    key: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    kind: Kind,
    min: i32,
    max: i32,
    step: i32,
    default: i32,
}

const fn percent(knob: Knob, key: &'static str, label: &'static str, about: &'static str) -> Spec {
    Spec {
        knob,
        key,
        label,
        about,
        kind: Kind::Percent,
        min: 0,
        max: 200,
        step: 10,
        default: 100,
    }
}

const fn pace(knob: Knob, key: &'static str, label: &'static str, about: &'static str) -> Spec {
    let mut spec = percent(knob, key, label, about);
    // At 0 a scene would stand still.
    (spec.min, spec.max) = (10, 400);
    spec
}

const ORDERS: [&str; 2] = ["shuffle", "in order"];
/// "custom" stands for everything that none of the others is.
const RENDERS: [&str; 5] = [
    "balanced",
    "quality",
    "performance",
    "lightweight",
    "custom",
];
const CUSTOM: i32 = RENDERS.len() as i32 - 1;
/// Pictures per second, detail and colours of the others.
const PRESETS: [[i32; 3]; 4] = [[30, 0, 0], [60, 0, 0], [60, 1, 1], [15, 1, 1]];
const DETAILS: [&str; 4] = ["full", "half", "third", "quarter"];
const COLORS: [&str; 3] = ["full", "few", "one"];

const LAYERS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"];

/// `range` is the least, the most, one step and the usual value.
const fn light(
    knob: Knob,
    key: &'static str,
    label: &'static str,
    range: [i32; 4],
    about: &'static str,
) -> Spec {
    let mut spec = percent(knob, key, label, about);
    [spec.min, spec.max, spec.step, spec.default] = range;
    spec
}

const STYLES: [&str; 3] = ["ascii", "dots", "blocks"];
const PAPERS: [&str; 3] = ["blend", "terminal", "black"];
const ZOOMS: [&str; 3] = ["off", "in", "out"];
const BACKGROUNDS: [&str; 3] = ["auto", "dark", "light"];

pub const SPECS: [Spec; 35] = [
    Spec {
        knob: Knob::Palette,
        key: "palette",
        label: "Palette",
        about: "the colours",
        kind: Kind::Choice(|n| Palette::ALL.get(n).map(|p| p.name())),
        min: 0,
        max: Palette::ALL.len() as i32 - 1,
        step: 1,
        default: 0,
    },
    Spec {
        knob: Knob::Background,
        key: "background",
        label: "Terminal is",
        about: "so that all colours stand out from its background; auto asks the terminal",
        kind: Kind::Choice(|n| BACKGROUNDS.get(n).copied()),
        min: 0,
        max: 2,
        step: 1,
        default: 0,
    },
    Spec {
        knob: Knob::Delay,
        key: "extra-delay",
        label: "Extra delay",
        about: "a speaker's delay is measured; this corrects the rest by eye and ear",
        kind: Kind::Seconds { off: false },
        min: -20,
        max: 50,
        step: 1,
        default: 0,
    },
    Spec {
        knob: Knob::Render,
        key: "render",
        label: "Render mode",
        about: "quality: smooth and fine. performance: smooth but coarser. lightweight: for a slow computer or SSH",
        kind: Kind::Choice(|n| RENDERS.get(n).copied()),
        min: 0,
        max: CUSTOM,
        step: 1,
        default: 0,
    },
    Spec {
        knob: Knob::Frames,
        key: "frame-rate",
        label: "  Frame rate",
        about: "pictures per second; this matters most for the load",
        kind: Kind::PerSecond,
        min: 10,
        max: 60,
        step: 5,
        default: 30,
    },
    Spec {
        knob: Knob::Detail,
        key: "detail",
        label: "  Detail",
        about: "for scenes that calculate every dot, such as mandelbrot, and for solid shapes in dots",
        kind: Kind::Choice(|n| DETAILS.get(n).copied()),
        min: 0,
        max: 3,
        step: 1,
        default: 0,
    },
    Spec {
        knob: Knob::Colors,
        key: "colors",
        label: "  Colours",
        about: "fewer means less to send to the terminal",
        kind: Kind::Choice(|n| COLORS.get(n).copied()),
        min: 0,
        max: 2,
        step: 1,
        default: 0,
    },
    Spec {
        knob: Knob::Style,
        key: "style",
        label: "Style",
        about: "ascii: plain characters. dots and blocks: fine pictures made of light",
        kind: Kind::Choice(|n| STYLES.get(n).copied()),
        min: 0,
        max: 2,
        step: 1,
        default: 0,
    },
    light(
        Knob::Glow,
        "glow",
        "Neon glow",
        [0, 200, 10, 100],
        "light around everything; not for plain ascii",
    ),
    Spec {
        knob: Knob::Paper,
        key: "paper",
        label: "Background",
        about: "terminal: yours, nothing is painted. blend: yours, with the glow mixed into its colour",
        kind: Kind::Choice(|n| PAPERS.get(n).copied()),
        min: 0,
        max: 2,
        step: 1,
        default: 0,
    },
    light(
        Knob::Trails,
        "trails",
        "Trails",
        [0, 95, 5, 30],
        "how long light stays; not for plain ascii",
    ),
    Spec {
        knob: Knob::Zoom,
        key: "zoom",
        label: "Zoom",
        about: "fly through endless copies of the scene, as in the wallpaper",
        kind: Kind::Choice(|n| ZOOMS.get(n).copied()),
        min: 0,
        max: 2,
        step: 1,
        default: 0,
    },
    light(
        Knob::ZoomSpeed,
        "zoom-speed",
        "  Zoom speed",
        [0, 300, 10, 100],
        "how fast you fly; music makes it faster",
    ),
    Spec {
        knob: Knob::ZoomLayers,
        key: "zoom-layers",
        label: "  Layers",
        about: "how many copies fly behind each other",
        kind: Kind::Choice(|n| LAYERS.get(n.checked_sub(1)?).copied()),
        min: 2,
        max: 10,
        step: 1,
        default: 5,
    },
    light(
        Knob::ZoomTurn,
        "zoom-rotation",
        "  Rotation",
        [-200, 200, 10, 20],
        "below 0 it turns the other way",
    ),
    Spec {
        knob: Knob::Mix,
        key: "mix",
        label: "Mix",
        about: "change the scene by itself; you always can with the arrow keys",
        kind: Kind::Switch,
        min: 0,
        max: 1,
        step: 1,
        default: 0,
    },
    Spec {
        knob: Knob::Every,
        key: "change-every",
        label: "Change after",
        about: "time with one scene",
        kind: Kind::Seconds { off: true },
        min: 0,
        max: 6000,
        step: 50,
        default: 300,
    },
    Spec {
        knob: Knob::Gap,
        key: "change-on-gap",
        label: "Change on gap of",
        about: "silence this long, as between songs, brings the next scene",
        kind: Kind::Seconds { off: true },
        min: 0,
        max: 50,
        step: 1,
        default: 5,
    },
    Spec {
        knob: Knob::Quiet,
        key: "gap-below",
        label: "Gap is below",
        about: "how much quieter than the music a gap is; nearer to 0 finds more gaps",
        kind: Kind::Decibels,
        min: -60,
        max: -10,
        step: 5,
        default: -40,
    },
    Spec {
        knob: Knob::Order,
        key: "order",
        label: "Order",
        about: "shuffle does not repeat a scene too soon",
        kind: Kind::Choice(|n| ORDERS.get(n).copied()),
        min: 0,
        max: 1,
        step: 1,
        default: 0,
    },
    Spec {
        knob: Knob::Transition,
        key: "transition",
        label: "Transition",
        about: "how one scene turns into the next",
        kind: Kind::Choice(|n| Transition::ALL.get(n).map(|t| t.name())),
        min: 0,
        max: Transition::ALL.len() as i32 - 1,
        step: 1,
        default: 0,
    },
    Spec {
        knob: Knob::Duration,
        key: "transition-time",
        label: "Transition time",
        about: "how long that takes",
        kind: Kind::Seconds { off: false },
        min: 2,
        max: 60,
        step: 2,
        default: 16,
    },
    pace(
        Knob::AllPace,
        "pace",
        "All scenes",
        "how fast every scene moves, whatever plays",
    ),
    percent(
        Knob::All,
        "reactivity",
        "All scenes",
        "everything below together, for every scene",
    ),
    percent(
        Knob::AllNotes,
        "notes",
        "  Notes",
        "the spectrum and the wave, in every scene",
    ),
    percent(
        Knob::AllBass,
        "bass",
        "  Bass",
        "slow swelling with low notes, in every scene",
    ),
    percent(
        Knob::AllBeat,
        "beat",
        "  Beat",
        "the kick on every beat, in every scene",
    ),
    percent(
        Knob::AllSpeed,
        "speed",
        "  Speed-up",
        "faster movement in louder music, in every scene",
    ),
    Spec {
        knob: Knob::InMix,
        key: "in-mix",
        label: "Part of the mix",
        about: "whether the mix shows this scene",
        kind: Kind::Switch,
        min: 0,
        max: 1,
        step: 1,
        default: 1,
    },
    pace(
        Knob::Pace,
        "pace",
        "Speed",
        "how fast this scene moves; multiplies with the speed of all",
    ),
    percent(
        Knob::Scene,
        "reactivity",
        "Reactivity",
        "everything below together, for this scene",
    ),
    percent(Knob::Notes, "notes", "  Notes", "the spectrum and the wave"),
    percent(Knob::Bass, "bass", "  Bass", "slow swelling with low notes"),
    percent(Knob::Beat, "beat", "  Beat", "the kick on every beat"),
    percent(
        Knob::Speed,
        "speed",
        "  Speed-up",
        "faster movement in louder music",
    ),
];

impl Knob {
    pub fn spec(self) -> &'static Spec {
        &SPECS[self as usize]
    }

    /// Whether every scene has its own.
    pub fn is_per_scene(self) -> bool {
        self as usize >= COMMON
    }
}

impl Spec {
    fn write(&self, value: i32) -> String {
        match self.kind {
            Kind::Switch => if value == 0 { "off" } else { "on" }.into(),
            Kind::Percent | Kind::Decibels | Kind::PerSecond => value.to_string(),
            Kind::Seconds { .. } => {
                let sign = if value < 0 { "-" } else { "" };
                format!("{sign}{}.{}", value.abs() / 10, value.abs() % 10)
            }
            Kind::Choice(name) => name(value as usize).unwrap_or_default().into(),
        }
    }

    fn read(&self, text: &str) -> Option<i32> {
        let value = match self.kind {
            Kind::Switch => match text {
                "on" | "yes" => 1,
                "off" | "no" => 0,
                _ => return None,
            },
            Kind::Percent | Kind::Decibels | Kind::PerSecond => text.parse().ok()?,
            Kind::Seconds { off: true } if text == "off" => 0,
            Kind::Seconds { .. } => {
                let seconds = text.parse::<f64>().ok().filter(|s| s.is_finite())?;
                (seconds * 10.0).round() as i32
            }
            Kind::Choice(name) => (0..=self.max).find(|n| name(*n as usize) == Some(text))?,
        };
        (self.min..=self.max).contains(&value).then_some(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    common: [i32; COMMON],
    scenes: [[i32; PER_SCENE]; SCENES.len()],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            common: std::array::from_fn(|n| SPECS[n].default),
            scenes: [std::array::from_fn(|n| SPECS[COMMON + n].default); SCENES.len()],
        }
    }
}

impl Settings {
    /// `scene` only matters for what every scene has.
    fn slot(&mut self, knob: Knob, scene: usize) -> &mut i32 {
        match (knob as usize).checked_sub(COMMON) {
            Some(own) => &mut self.scenes[scene % SCENES.len()][own],
            None => &mut self.common[knob as usize],
        }
    }

    pub fn get(&self, knob: Knob, scene: usize) -> i32 {
        match (knob as usize).checked_sub(COMMON) {
            Some(own) => self.scenes[scene % SCENES.len()][own],
            None => self.common[knob as usize],
        }
    }

    pub fn is_on(&self, knob: Knob, scene: usize) -> bool {
        self.get(knob, scene) != 0
    }

    pub fn seconds(&self, knob: Knob) -> f32 {
        self.get(knob, 0) as f32 / 10.0
    }

    pub fn palette(&self) -> Palette {
        Palette::ALL[self.get(Knob::Palette, 0) as usize % Palette::ALL.len()]
    }

    pub fn transition(&self) -> Transition {
        Transition::ALL[self.get(Knob::Transition, 0) as usize % Transition::ALL.len()]
    }

    pub fn frame_time(&self) -> Duration {
        Duration::from_secs(1) / self.get(Knob::Frames, 0).max(1) as u32
    }

    /// A delay with the correction by hand.
    pub fn corrected(&self, delay: Duration) -> Duration {
        let extra = f64::from(self.get(Knob::Delay, 0)) / 10.0;
        Duration::from_secs_f64((delay.as_secs_f64() + extra).max(0.0))
    }

    /// Moves by some steps. Sliders stop at their ends; `around` lets switches
    /// and choices begin again.
    pub fn adjust(&mut self, knob: Knob, scene: usize, steps: i32, around: bool) {
        let spec = knob.spec();
        let slot = self.slot(knob, scene);
        let value = *slot + steps * spec.step;
        *slot = match spec.kind {
            Kind::Switch | Kind::Choice(_) if around => {
                spec.min + (value - spec.min).rem_euclid(spec.max - spec.min + 1)
            }
            _ => value.clamp(spec.min, spec.max),
        };
        if knob == Knob::Render && *slot == CUSTOM {
            // Not something to choose.
            *slot = if steps < 0 { CUSTOM - 1 } else { 0 };
        }
        self.match_render(knob);
    }

    /// Keeps the render mode and what it stands for in step.
    fn match_render(&mut self, changed: Knob) {
        const PARTS: [Knob; 3] = [Knob::Frames, Knob::Detail, Knob::Colors];
        if changed == Knob::Render {
            if let Some(preset) = PRESETS.get(self.get(Knob::Render, 0) as usize) {
                for (part, value) in PARTS.into_iter().zip(preset) {
                    *self.slot(part, 0) = *value;
                }
            }
        } else if PARTS.contains(&changed) {
            let now = PARTS.map(|part| self.get(part, 0));
            let preset = PRESETS.iter().position(|preset| *preset == now);
            *self.slot(Knob::Render, 0) = preset.map_or(CUSTOM, |n| n as i32);
        }
    }

    pub fn reset(&mut self, knob: Knob, scene: usize) {
        *self.slot(knob, scene) = knob.spec().default;
        self.match_render(knob);
    }

    /// Sets a value from text as it stands in the file. False if it is not valid.
    pub fn set(&mut self, knob: Knob, scene: usize, text: &str) -> bool {
        match knob.spec().read(text) {
            Some(value) => {
                *self.slot(knob, scene) = value;
                self.match_render(knob);
                true
            }
            None => false,
        }
    }

    /// The value as people read it.
    pub fn show(&self, knob: Knob, scene: usize) -> String {
        let (spec, value) = (knob.spec(), self.get(knob, scene));
        match spec.kind {
            Kind::Seconds { off: true } if value == 0 => "off".into(),
            Kind::Seconds { .. } if value % 10 == 0 => format!("{} s", value / 10),
            Kind::Seconds { .. } => format!("{} s", spec.write(value)),
            Kind::Percent => format!("{value}%"),
            Kind::PerSecond => format!("{value} fps"),
            Kind::Decibels => format!("{value} dB"),
            Kind::Switch | Kind::Choice(_) => spec.write(value),
        }
    }

    /// Where the value is between its ends, for something that is a slider.
    pub fn slider(&self, knob: Knob, scene: usize) -> Option<f32> {
        let spec = knob.spec();
        match spec.kind {
            Kind::Switch | Kind::Choice(_) => None,
            _ => {
                let part = self.get(knob, scene) - spec.min;
                Some(part as f32 / (spec.max - spec.min) as f32)
            }
        }
    }

    /// The sound as a scene gets it: more or less of each part.
    pub fn tune(&self, sound: &Sound, scene: usize) -> Sound {
        let share = |knob| self.get(knob, scene) as f32 / 100.0;
        let both = share(Knob::All) * share(Knob::Scene);
        // Limited, because shapes would fall apart at many times the usual.
        let part = |knob, value: f32, most: f32| {
            let all = match knob {
                Knob::Notes => Knob::AllNotes,
                Knob::Bass => Knob::AllBass,
                Knob::Beat => Knob::AllBeat,
                _ => Knob::AllSpeed,
            };
            (value * both * share(all) * share(knob)).min(most)
        };
        Sound {
            bands: sound.bands.map(|band| part(Knob::Notes, band, 1.6)),
            wave: sound
                .wave
                .iter()
                .map(|sample| part(Knob::Notes, sample.abs(), 1.4).copysign(*sample))
                .collect(),
            level: part(Knob::Speed, sound.level, 2.0),
            bass: part(Knob::Bass, sound.bass, 1.5),
            treble: part(Knob::Notes, sound.treble, 1.6),
            beat: part(Knob::Beat, sound.beat, 2.0),
            rush: part(Knob::Speed, sound.beat, 2.0),
            hit: sound.hit,
            loudness: sound.loudness,
        }
    }

    pub fn style(&self) -> Style {
        match self.get(Knob::Style, 0) {
            0 => Style::Ascii,
            1 => Style::Dots,
            _ => Style::Blocks,
        }
    }

    /// Whether scenes are shown as light. Else they are plain characters.
    pub fn is_art(&self) -> bool {
        self.style() != Style::Ascii || self.get(Knob::Zoom, 0) != 0
    }

    /// How many times as high as wide a cell of the canvas is.
    pub(super) fn tall(&self) -> f32 {
        let (across, down) = self.style().dots();
        2.0 * across as f32 / down as f32
    }

    /// How many times as fast as usual a scene moves.
    pub fn pace(&self, scene: usize) -> f32 {
        let share = |knob| self.get(knob, scene) as f32 / 100.0;
        share(Knob::AllPace) * share(Knob::Pace)
    }

    /// The scenes that the mix may show. Never none.
    pub fn mixed(&self) -> Vec<usize> {
        let all = 0..SCENES.len();
        let chosen: Vec<usize> = all
            .clone()
            .filter(|n| self.is_on(Knob::InMix, *n))
            .collect();
        if chosen.is_empty() {
            all.collect()
        } else {
            chosen
        }
    }

    /// One `name = value` per line. Scenes are only named where they differ
    /// from the usual.
    pub fn to_text(&self) -> String {
        let mut text = String::from("# Settings of the ad-hoc-tunes visualizer.\n");
        for spec in &SPECS[..COMMON] {
            let value = spec.write(self.get(spec.knob, 0));
            text += &format!("{} = {value}\n", spec.key);
        }
        for (scene, entry) in SCENES.iter().enumerate() {
            for spec in &SPECS[COMMON..] {
                let value = self.get(spec.knob, scene);
                if value != spec.default {
                    text += &format!("{}.{} = {}\n", entry.name, spec.key, spec.write(value));
                }
            }
        }
        text
    }

    /// Reads what `to_text` wrote. Lines that make no sense are left out and
    /// returned, so a mistake in one line does not lose the others.
    pub fn from_text(text: &str) -> (Self, Vec<String>) {
        let mut this = Self::default();
        let mut wrong = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if this.read_line(line).is_none() {
                wrong.push(line.to_owned());
            }
        }
        (this, wrong)
    }

    fn read_line(&mut self, line: &str) -> Option<()> {
        let (name, value) = line.split_once('=')?;
        let (name, value) = (name.trim(), value.trim());
        let (scene, specs, key) = match name.split_once('.') {
            Some((scene, key)) => {
                let scene = SCENES.iter().position(|entry| entry.name == scene)?;
                (scene, &SPECS[COMMON..], key)
            }
            None => (0, &SPECS[..COMMON], name),
        };
        let spec = specs.iter().find(|spec| spec.key == key)?;
        self.set(spec.knob, scene, value).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_in_the_order_of_the_knobs_and_its_defaults_are_valid() {
        for (index, spec) in SPECS.iter().enumerate() {
            assert_eq!(spec.knob as usize, index);
            for value in [spec.min, spec.default, spec.max] {
                assert_eq!(spec.read(&spec.write(value)), Some(value), "{}", spec.key);
            }
            assert_eq!(spec.knob.is_per_scene(), index >= 28);
        }
    }

    #[test]
    fn a_file_keeps_everything_and_survives_mistakes() {
        let mut settings = Settings::default();
        for (n, spec) in SPECS.iter().enumerate() {
            settings.adjust(spec.knob, n, -1, true);
        }
        let text = settings.to_text();
        assert_eq!(Settings::from_text(&text), (settings, Vec::new()));

        let text = "mix = on\nfoo = 1\nreactivity = 900\ncube.bass = 5\nnonsense\n\
                    change-every = inf\ndonut.bass = 50\n";
        let (settings, wrong) = Settings::from_text(text);
        assert_eq!(wrong.len(), 5);
        assert!(settings.is_on(Knob::Mix, 0));
        assert_eq!(settings.get(Knob::Bass, 0), 50);
        assert_eq!(settings.get(Knob::Bass, 1), 100);
    }

    #[test]
    fn sliders_stop_and_choices_go_around() {
        let mut settings = Settings::default();
        settings.adjust(Knob::All, 0, 99, true);
        assert_eq!(settings.show(Knob::All, 0), "200%");
        assert_eq!(settings.slider(Knob::All, 0), Some(1.0));
        settings.adjust(Knob::Palette, 0, -1, true);
        assert_eq!(settings.palette(), Palette::Paper);
        settings.adjust(Knob::Palette, 0, 1, false);
        assert_eq!(settings.palette(), Palette::Paper);
        settings.adjust(Knob::Gap, 0, -99, false);
        assert_eq!(settings.show(Knob::Gap, 0), "off");
    }

    #[test]
    fn a_render_mode_sets_its_parts_and_they_make_it_custom() {
        let mut settings = Settings::default();
        assert!(settings.set(Knob::Render, 0, "lightweight"));
        assert_eq!(settings.show(Knob::Frames, 0), "15 fps");
        assert_eq!(settings.show(Knob::Detail, 0), "half");
        settings.adjust(Knob::Frames, 0, 1, false);
        assert_eq!(settings.show(Knob::Render, 0), "custom");
        settings.adjust(Knob::Frames, 0, -1, false);
        assert_eq!(settings.show(Knob::Render, 0), "lightweight");
        settings.adjust(Knob::Render, 0, 1, true);
        assert_eq!(settings.show(Knob::Render, 0), "balanced");
        settings.adjust(Knob::Render, 0, -1, true);
        assert_eq!(settings.show(Knob::Render, 0), "lightweight");
        for (index, preset) in PRESETS.iter().enumerate() {
            let own = PRESETS.iter().position(|other| other == preset);
            assert_eq!(own, Some(index));
        }
    }

    #[test]
    fn the_extra_delay_goes_both_ways_but_not_into_the_future() {
        let mut settings = Settings::default();
        let second = Duration::from_secs(1);
        settings.adjust(Knob::Delay, 0, -5, false);
        assert_eq!(settings.show(Knob::Delay, 0), "-0.5 s");
        assert_eq!(settings.corrected(second), second / 2);
        assert_eq!(settings.corrected(Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn all_scene_and_part_multiply() {
        let sound = Sound {
            bass: 0.8,
            beat: 0.8,
            ..Sound::default()
        };
        let mut settings = Settings::default();
        settings.adjust(Knob::All, 0, -5, false);
        settings.adjust(Knob::Scene, 3, -5, false);
        settings.adjust(Knob::Beat, 3, -10, false);
        assert!((settings.tune(&sound, 0).bass - 0.4).abs() < 1e-6);
        let tuned = settings.tune(&sound, 3);
        assert!((tuned.bass - 0.2).abs() < 1e-6);
        assert_eq!(tuned.beat, 0.0);
    }

    #[test]
    fn each_part_has_a_slider_for_all_scenes() {
        let mut sound = Sound::default();
        (sound.bands[0], sound.bass, sound.beat, sound.level) = (0.8, 0.8, 0.8, 0.8);
        let parts = |s: &Sound| [s.bands[0], s.bass, s.beat, s.level];
        let knobs = [Knob::AllNotes, Knob::AllBass, Knob::AllBeat, Knob::AllSpeed];
        for (n, knob) in knobs.into_iter().enumerate() {
            let mut settings = Settings::default();
            assert!(settings.set(knob, 0, "50"));
            for scene in 0..SCENES.len() {
                let tuned = parts(&settings.tune(&sound, scene));
                for (other, value) in tuned.into_iter().enumerate() {
                    let expected = if other == n { 0.4 } else { 0.8 };
                    assert!((value - expected).abs() < 1e-6, "{knob:?} {scene}");
                }
            }
            assert_eq!(Settings::from_text(&settings.to_text()).0, settings);
        }
    }
}
