//! Watches the wallpaper in every look, with and without sound.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ad_hoc_tunes::visual::Sound;
use ad_hoc_tunes::wallpaper::{Cell, Kind, Knob, SPECS, Settings, Wallpaper, looks};

const FRAME: Duration = Duration::from_millis(33);

/// Notes that wander, a bass, and a beat twice a second.
fn music(frame: usize) -> Sound {
    let mut sound = Sound::default();
    let time = frame as f32 / 30.0;
    for (n, band) in sound.bands.iter_mut().enumerate() {
        *band = (0.5 + 0.5 * (n as f32 * 0.5 - time * 2.0).sin()) * (1.0 - n as f32 / 60.0);
    }
    let since = (time * 2.0).fract() / 2.0;
    sound.beat = (-since * 6.0).exp();
    (sound.bass, sound.level) = (0.3 + 0.5 * sound.beat, 0.4);
    (sound.hit, sound.loudness) = (frame.is_multiple_of(15), 0.8);
    sound
}

/// Looks at many things at the same time, because every picture takes a while.
fn each<T: Sync>(all: &[T], check: impl Fn(&T) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get()) {
            scope.spawn(|| {
                while let Some(one) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    check(one);
                }
            });
        }
    });
}

fn look(name: &str) -> Wallpaper {
    let mut settings = Settings::default();
    assert!(settings.set("look", name));
    Wallpaper::new(settings, 11)
}

/// For the eye: `TUNES_PICTURES=folder cargo test --release --test wallpaper -- --ignored`
#[test]
#[ignore = "writes pictures"]
fn pictures() {
    let folder = std::env::var("TUNES_PICTURES").unwrap();
    let style = std::env::var("TUNES_STYLE").unwrap_or("dots".into());
    for name in looks() {
        let mut wallpaper = look(name);
        assert!(wallpaper.settings.set("style", &style));
        let start = Instant::now();
        let mut changed = 0;
        let mut last: Vec<Cell> = Vec::new();
        for frame in 0..600 {
            wallpaper.advance(FRAME, &music(frame), 120, 40);
            let cells = wallpaper.picture().0;
            changed += last.iter().zip(cells).filter(|(a, b)| a != b).count();
            last = cells.to_vec();
        }
        println!(
            "{name}: {:?} a picture, {} of 4800 cells new",
            start.elapsed() / 600,
            changed / 599
        );
        let lines: Vec<String> = last
            .iter()
            .map(|c| {
                format!(
                    "{} {:?} {:?}",
                    c.symbol as u32,
                    c.ink,
                    c.paper.unwrap_or_default()
                )
            })
            .collect();
        std::fs::write(format!("{folder}/{name}.txt"), lines.join("\n")).unwrap();
    }
}

fn is_lit(cell: &Cell) -> bool {
    !matches!(cell.symbol, ' ' | '\u{2800}') && cell.ink != (0, 0, 0)
}

fn lit(wallpaper: &Wallpaper) -> usize {
    wallpaper
        .picture()
        .0
        .iter()
        .filter(|cell| is_lit(cell))
        .count()
}

#[test]
fn no_look_ever_goes_dark_or_jumps() {
    let mut all = Vec::new();
    for name in looks() {
        all.extend([(name, true), (name, false)]);
    }
    each(&all, |&(name, sounds)| {
        {
            let mut wallpaper = look(name);
            let (mut least, mut jump, mut before) = (usize::MAX, 0.0f32, None);
            // Two minutes, with many new patterns.
            for frame in 0..3600 {
                let sound = if sounds {
                    music(frame)
                } else {
                    Sound::default()
                };
                wallpaper.advance(FRAME, &sound, 80, 24);
                let now = lit(&wallpaper);
                least = least.min(now);
                if let Some(before) = before.replace(now) {
                    jump = jump.max((now as f32 - before as f32).abs() / 1920.0);
                }
            }
            println!("{name} sound {sounds}: least {least} of 1920, jump {jump:.2}");
            assert!(least > 40, "{name} is dark: {least}");
            assert!(jump < 0.25, "{name} jumps: {jump}");
        }
    });
}

#[test]
fn nothing_stands_still_while_music_plays() {
    each(looks(), |name| {
        let mut wallpaper = look(name);
        let mut past: Vec<Vec<Cell>> = Vec::new();
        for frame in 0..900 {
            wallpaper.advance(FRAME, &music(frame), 80, 24);
            past.push(wallpaper.picture().0.to_vec());
        }
        let mut worst = 0.0f32;
        for second in past[60..].windows(31).step_by(15) {
            let last = &second[30];
            let still = (0..last.len())
                .filter(|n| is_lit(&last[*n]) && second.iter().all(|cells| cells[*n] == last[*n]))
                .count();
            let all = last.iter().filter(|cell| is_lit(cell)).count();
            worst = worst.max(still as f32 / all as f32);
        }
        println!("{name}: {worst:.3} stands still");
        assert!(worst < 0.05, "{name}: {worst}");
    });
}

#[test]
fn every_setting_changes_the_picture_and_no_size_breaks_it() {
    let show = |settings: Settings, (width, height): (usize, usize)| {
        let mut wallpaper = Wallpaper::new(settings, 3);
        for frame in 0..600 {
            wallpaper.advance(FRAME, &music(frame), width, height);
        }
        assert_eq!(wallpaper.picture().0.len(), width * height);
        wallpaper.picture().0.to_vec()
    };
    let usual = show(Settings::default(), (60, 20));
    each(&SPECS, |spec| {
        for value in [spec.min, spec.max] {
            let mut settings = Settings::default();
            let text = match spec.kind {
                Kind::Choice(names) => names[value as usize].to_owned(),
                Kind::Number(_) => value.to_string(),
                Kind::Seconds => (value as f32 / 10.0).to_string(),
            };
            assert!(settings.set(spec.key, &text), "{} {text}", spec.key);
            let same = settings == Settings::default();
            let picture = show(settings, (60, 20));
            // How often it is drawn, and a name, are nothing to see.
            // The terminal's own background shows only where nothing glows.
            let is_mix = spec.knob as usize >= Knob::Mix as usize;
            let unseen = is_mix
                || matches!(spec.knob, Knob::Frames | Knob::Background)
                || matches!(text.as_str(), "custom" | "quality");
            assert!(same || unseen || picture != usual, "{} {text}", spec.key);
        }
    });
    for size in [(0, 0), (1, 1), (3, 200), (300, 2)] {
        for style in ["dots", "blocks", "ascii"] {
            let mut settings = Settings::default();
            settings.set("style", style);
            show(settings, size);
        }
    }
}

#[test]
fn the_terminal_shows_through_where_nothing_glows() {
    let mut wallpaper = look("neon");
    assert!(wallpaper.settings.set("background", "terminal"));
    for frame in 0..100 {
        wallpaper.advance(FRAME, &music(frame), 80, 24);
    }
    assert!(
        wallpaper
            .picture()
            .0
            .iter()
            .any(|cell| cell.paper.is_none())
    );
}

#[test]
fn the_shape_and_the_screen_react_to_sound_on_their_own() {
    let show = |shape: &str, screen: &str, sounds: bool| {
        let mut wallpaper = look("neon");
        assert!(wallpaper.settings.set("shape", shape));
        assert!(wallpaper.settings.set("screen", screen));
        for frame in 0..100 {
            let sound = if sounds {
                music(frame)
            } else {
                Sound::default()
            };
            wallpaper.advance(FRAME, &sound, 80, 24);
        }
        wallpaper.picture().0.to_vec()
    };
    let silent = show("100", "100", false);
    assert!(
        show("0", "0", true) == silent,
        "it reacts though it should not"
    );
    let (shape, screen) = (show("100", "0", true), show("0", "100", true));
    assert!(shape != silent && screen != silent && shape != screen);
}

#[test]
fn the_mix_moves_cleanly_from_one_to_the_next() {
    let orders = ["shuffle", "in order", "random"];
    let mut all = Vec::new();
    for order in orders {
        for transition in ["fade", "iris", "wipe", "dissolve"] {
            all.push((order, transition));
        }
    }
    each(&all, |&(order, transition)| {
        let mut wallpaper = look("neon");
        for (key, value) in [
            ("mix", "on"),
            ("every", "5"),
            ("gap", "off"),
            ("transition-time", "2"),
            ("order", order),
            ("transition", transition),
        ] {
            assert!(wallpaper.settings.set(key, value), "{key}");
        }
        let (mut before, mut jump, mut least) = (None, 0.0f32, usize::MAX);
        let mut seen = vec![wallpaper.settings.parts()];
        // A minute: eleven changes, and one asked for in the middle of another.
        for frame in 0..1820 {
            if frame == 180 {
                wallpaper.next();
            }
            wallpaper.advance(FRAME, &music(frame), 80, 24);
            let now = lit(&wallpaper);
            least = least.min(now);
            if let Some(before) = before.replace(now) {
                jump = jump.max((now as f32 - before as f32).abs() / 1920.0);
            }
            if seen.last() != Some(&wallpaper.settings.parts()) {
                seen.push(wallpaper.settings.parts());
            }
        }
        println!(
            "{order} {transition}: least {least}, jump {jump:.2}, {} seen",
            seen.len()
        );
        assert!(least > 40, "{order} {transition} is dark: {least}");
        assert!(jump < 0.25, "{order} {transition} jumps: {jump}");
        assert!((11..=14).contains(&seen.len()), "{order}: {}", seen.len());
        let looks = seen.iter().filter(|parts| {
            let mut settings = Settings::default();
            settings.set_parts(**parts);
            settings.show(Knob::Look) != "custom"
        });
        // Random ones are none of the looks. The first one is where it began.
        assert_eq!(
            looks.count(),
            if order == "random" { 1 } else { seen.len() }
        );
    });
}

#[test]
fn a_gap_in_the_sound_changes_the_wallpaper_once_and_only_to_chosen_looks() {
    let mut wallpaper = look("neon");
    for key in ["mix-mandala", "mix-nebula", "mix-warp", "mix-lattice"] {
        assert!(wallpaper.settings.set(key, "off"));
    }
    assert!(wallpaper.settings.set("mix", "on") && wallpaper.settings.set("every", "off"));
    let mut seen = Vec::new();
    for frame in 0..900 {
        // Ten seconds of music, then five of silence, and again.
        let sound = if frame % 450 < 300 {
            music(frame)
        } else {
            Sound::default()
        };
        wallpaper.advance(FRAME, &sound, 40, 12);
        let look = wallpaper.settings.show(Knob::Look);
        if seen.last() != Some(&look) {
            seen.push(look);
        }
    }
    assert_eq!(seen, ["neon", "calm", "neon"]);
}
