//! Watches every scene of the visualizer for a long time.

use std::f32::consts::TAU;
use std::time::Duration;

use ad_hoc_tunes::audio::{Frame, Spectrum};
use ad_hoc_tunes::domain::SampleRate;
use ad_hoc_tunes::visual::{Cell, Ear, Knob, SCENES, Settings, Show, Sound};

const SIZE: (usize, usize) = (60, 20);

/// A chord with a little beat left over.
fn music() -> Sound {
    let mut ear = Ear::new();
    for picture in 0..60 {
        let frames: Vec<Frame> = (0..Spectrum::FRAMES)
            .map(|n| {
                let t = (n + picture * 1470) as f32 / 44_100.0;
                let notes = [55.0, 220.0, 554.0, 1320.0, 5000.0];
                let sum: f32 = notes.iter().map(|note| (TAU * note * t).sin()).sum();
                let sample = sum * 0.16;
                Frame {
                    left: sample,
                    right: sample,
                }
            })
            .collect();
        ear.hear(&frames, SampleRate::CD, 1.0 / 30.0);
    }
    let mut sound = ear.sound.clone();
    (sound.beat, sound.rush) = (0.2, 0.2);
    sound
}

/// How much of the screen is filled at the emptiest moment, and the largest
/// share of it that changes from one picture to the next.
fn extremes(index: usize, sound: &Sound, seconds: usize, detail: &str) -> (f32, f32) {
    let mut settings = Settings::default();
    assert!(settings.set(Knob::Detail, 0, detail));
    let mut show = Show::new(index, settings);
    let mut last: Option<Vec<Cell>> = None;
    let (mut emptiest, mut jump) = (1.0f32, 0.0f32);
    for _ in 0..seconds * 30 {
        show.advance(Duration::from_millis(33), sound, SIZE.0, SIZE.1);
        let cells = show.canvas().cells().to_vec();
        let ink = cells.iter().filter(|cell| cell.symbol() != ' ').count();
        emptiest = emptiest.min(ink as f32 / cells.len() as f32);
        if let Some(last) = last {
            let changes = last.iter().zip(&cells);
            let changes: f32 = changes.map(|(a, b)| (a.light - b.light).abs()).sum();
            jump = jump.max(changes / ink.max(1) as f32);
        }
        last = Some(cells);
    }
    (emptiest, jump)
}

fn watch(seconds: usize, detail: &str) {
    let sounds = [("silence", Sound::default()), ("music", music())];
    std::thread::scope(|scope| {
        for (index, entry) in SCENES.iter().enumerate() {
            for (name, sound) in &sounds {
                scope.spawn(move || {
                    let (emptiest, jump) = extremes(index, sound, seconds, detail);
                    println!(
                        "{:<11} {name}: {emptiest:.3} full, {jump:.3} jump",
                        entry.name
                    );
                    assert!(emptiest > 0.04, "{} is black in {name}", entry.name);
                    // Everything new at once would be near 1.
                    assert!(jump < 0.6, "{} jumps in {name}: {jump}", entry.name);
                });
            }
        }
    });
}

/// In the coarsest detail, which does not change on a slow computer.
#[test]
fn no_scene_is_ever_black_or_jumps() {
    watch(20, "quarter");
}

/// Long enough for every scene to begin again.
#[test]
#[ignore = "slow without --release"]
fn no_scene_is_ever_black_or_jumps_in_ten_minutes() {
    watch(600, "full");
}

/// The largest share of the ink that has stood still for a second, and the mean.
fn still(show: &mut Show, sound: &Sound, seconds: usize) -> (f32, f32) {
    let mut last: Vec<Cell> = Vec::new();
    let mut since: Vec<usize> = Vec::new();
    let (mut worst, mut sum) = (0.0f32, 0.0);
    for _ in 0..seconds * 30 {
        show.advance(Duration::from_millis(33), sound, SIZE.0, SIZE.1);
        let cells = show.canvas().cells();
        since.resize(cells.len(), 0);
        last.resize(cells.len(), Cell::default());
        let (mut ink, mut stuck) = (0, 0);
        for ((cell, old), since) in cells.iter().zip(&mut last).zip(&mut since) {
            let same = cell.symbol() == old.symbol()
                && (cell.light - old.light).abs() < 0.02
                && (cell.hue - old.hue).abs() < 0.01;
            if same {
                *since += 1;
            } else {
                (*old, *since) = (*cell, 0);
            }
            if cell.symbol() != ' ' {
                ink += 1;
                stuck += usize::from(*since >= 30);
            }
        }
        let share = stuck as f32 / ink.max(1) as f32;
        worst = worst.max(share);
        sum += share;
    }
    (worst, sum / (seconds * 30) as f32)
}

/// The music here is one steady chord, which is harder than any real music.
#[test]
fn nothing_stands_still_while_there_is_music() {
    let sound = music();
    std::thread::scope(|scope| {
        for (index, entry) in SCENES.iter().enumerate() {
            let sound = &sound;
            scope.spawn(move || {
                let mut settings = Settings::default();
                assert!(settings.set(Knob::Detail, 0, "half"));
                let (worst, mean) = still(&mut Show::new(index, settings), sound, 20);
                println!("{:<11} worst {worst:.2} mean {mean:.2}", entry.name);
                assert!(worst < 0.12, "{} stands still: {worst}", entry.name);
            });
        }
    });
}

/// Also not while one scene turns into the next.
#[test]
fn nothing_stands_still_during_the_changes_of_the_mix() {
    let sound = music();
    for style in ["morph", "dissolve", "melt", "iris", "wipe"] {
        let mut settings = Settings::default();
        for (knob, value) in [
            (Knob::Mix, "on"),
            (Knob::Every, "5"),
            (Knob::Duration, "4"),
            (Knob::Transition, style),
            (Knob::Detail, "quarter"),
        ] {
            assert!(settings.set(knob, 0, value), "{value}");
        }
        let (worst, mean) = still(&mut Show::new(0, settings), &sound, 40);
        println!("{style:<9} worst {worst:.2} mean {mean:.2}");
        assert!(worst < 0.12, "{style} stands still: {worst}");
    }
}

/// Shows a scene as light, and returns how many characters are lit at the
/// darkest moment, the largest change of that from one picture to the next, and
/// the share of the last picture that stood still for a second. The first two are
/// shares of the window.
fn watch_light(index: usize, style: &str, zoom: &str, sound: &Sound) -> (f32, f32, f32) {
    let mut settings = Settings::default();
    assert!(settings.set(Knob::Style, 0, style) && settings.set(Knob::Zoom, 0, zoom));
    let mut show = Show::new(index, settings);
    let (mut least, mut jump, mut before) = (1.0f32, 0.0f32, None);
    let mut past = Vec::new();
    for picture in 0..450 {
        show.advance(Duration::from_millis(33), sound, SIZE.0, SIZE.1);
        let (cells, width) = show.art().unwrap();
        assert_eq!((cells.len(), width), (SIZE.0 * SIZE.1, SIZE.0));
        let lit = cells.iter().filter(|cell| cell.symbol != ' ').count();
        let lit = lit as f32 / cells.len() as f32;
        if picture > 15 {
            least = least.min(lit);
            jump = before.map_or(jump, |before: f32| jump.max((lit - before).abs()));
        }
        before = Some(lit);
        if picture >= 420 {
            past.push(cells.to_vec());
        }
    }
    let last = past.last().unwrap();
    let lit = (0..last.len()).filter(|n| last[*n].symbol != ' ');
    let (mut all, mut still) = (0, 0);
    for n in lit {
        all += 1;
        still += usize::from(past.iter().all(|cells| cells[n] == last[n]));
    }
    (least, jump, still as f32 / all.max(1) as f32)
}

#[test]
fn every_scene_works_as_light_in_every_style_and_zoom() {
    let all: Vec<(usize, &str, &str)> = (0..SCENES.len())
        .flat_map(|index| {
            let ways = [("dots", "off"), ("blocks", "off"), ("dots", "in")];
            let more = [("blocks", "out"), ("ascii", "in")];
            ways.into_iter()
                .chain(more)
                .map(move |(a, b)| (index, a, b))
        })
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let sound = music();
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get()) {
            scope.spawn(|| {
                while let Some(&(index, style, zoom)) =
                    all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let name = SCENES[index].name;
                    for (sound, plays) in [(&sound, true), (&Sound::default(), false)] {
                        let (least, jump, still) = watch_light(index, style, zoom, sound);
                        println!("{name} {style} {zoom} {plays}: {least:.2} {jump:.2} {still:.2}");
                        assert!(least > 0.02, "{name} {style} {zoom} is dark: {least}");
                        assert!(jump < 0.25, "{name} {style} {zoom} jumps: {jump}");
                        assert!(!plays || still < 0.3, "{name} {style} {zoom}: {still}");
                    }
                }
            });
        }
    });
}

#[test]
fn light_fits_every_window_and_survives_changes_of_scene_and_style() {
    let mut show = Show::new(0, Settings::default());
    let sound = music();
    let sizes = [
        (0, 0),
        (1, 1),
        (2, 70),
        (90, 2),
        (50, 16),
        (50, 16),
        (50, 16),
    ];
    for (n, style) in ["dots", "blocks", "ascii", "dots"].into_iter().enumerate() {
        for zoom in ["in", "out", "off"] {
            assert!(show.settings.set(Knob::Style, 0, style));
            assert!(show.settings.set(Knob::Zoom, 0, zoom));
            for (width, height) in sizes {
                show.next();
                for _ in 0..4 {
                    show.advance(Duration::from_millis(33), &sound, width, height);
                    if let Some((cells, _)) = show.art() {
                        assert_eq!(cells.len(), width * height, "{n} {style} {zoom}");
                    }
                }
            }
        }
    }
}

/// For the eye: `TUNES_PICTURES=folder cargo test --release --test scenes -- --ignored pictures`
#[test]
#[ignore = "writes pictures"]
fn pictures() {
    let folder = std::env::var("TUNES_PICTURES").unwrap();
    let sound = music();
    for style in ["dots", "blocks", "ascii"] {
        for zoom in ["off", "in"] {
            for (index, entry) in SCENES.iter().enumerate() {
                let mut settings = Settings::default();
                assert!(settings.set(Knob::Style, 0, style) && settings.set(Knob::Zoom, 0, zoom));
                let mut show = Show::new(index, settings);
                let start = std::time::Instant::now();
                for _ in 0..150 {
                    show.advance(Duration::from_millis(33), &sound, 120, 40);
                }
                let took = start.elapsed() / 150;
                println!("{style} {zoom} {}: {took:?}", entry.name);
                let Some((cells, _)) = show.art() else {
                    continue;
                };
                let lines: Vec<String> = cells
                    .iter()
                    .map(|c| {
                        let paper = c.paper.unwrap_or_default();
                        format!("{} {:?} {paper:?}", c.symbol as u32, c.ink)
                    })
                    .collect();
                let file = format!("{folder}/{style}-{zoom}-{}.txt", entry.name);
                std::fs::write(file, lines.join("\n")).unwrap();
            }
        }
    }
}
