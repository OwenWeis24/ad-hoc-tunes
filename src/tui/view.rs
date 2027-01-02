//! Draws the state. Colours are exact where the terminal says that it can show
//! them, and otherwise the terminal's own 16.

use std::cell::Cell;
use std::sync::LazyLock;
use std::time::Duration;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Clear, List, ListItem, ListState, Padding, Paragraph, Scrollbar,
    ScrollbarOrientation, ScrollbarState, Wrap,
};

use super::app::{App, Folder, Mode, System};
use crate::visual::{BANDS, Glyph, Knob, SCENES, SPECS};
use crate::wallpaper;

struct Theme {
    accent: Color,
    dim: Color,
    border: Color,
    warning: Color,
    /// From the bottom of a bar to its top.
    low: (u8, u8, u8),
    high: (u8, u8, u8),
    exact: bool,
}

thread_local! {
    /// Set for every picture, because the setting can change.
    static LIGHT: Cell<bool> = const { Cell::new(false) };
}

/// Whether the terminal shows exact colours. Every console of Windows 10 and 11 does,
/// without saying so.
static EXACT: LazyLock<bool> = LazyLock::new(|| {
    cfg!(windows) || std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit")
});

fn theme() -> Theme {
    let light = LIGHT.get();
    let pick = |on_dark: (u8, u8, u8), on_light: (u8, u8, u8), plain: [Color; 2]| {
        let (r, g, b) = if light { on_light } else { on_dark };
        if *EXACT {
            Color::Rgb(r, g, b)
        } else {
            plain[usize::from(light)]
        }
    };
    Theme {
        accent: pick((94, 234, 212), (0, 112, 104), [Color::Cyan, Color::Blue]),
        dim: pick((125, 135, 155), (95, 103, 120), [Color::DarkGray; 2]),
        border: pick((70, 80, 105), (165, 172, 188), [Color::DarkGray; 2]),
        warning: pick((251, 191, 36), (160, 85, 0), [Color::Yellow, Color::Red]),
        low: if light {
            (20, 110, 170)
        } else {
            (45, 160, 220)
        },
        high: if light {
            (165, 40, 185)
        } else {
            (232, 121, 249)
        },
        exact: *EXACT,
    }
}

const BLOCKS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

const HOME_KEYS: [(&str, &str); 13] = [
    ("o  Enter", "output: this computer or a Sonos speaker"),
    ("+ -", "volume of this computer"),
    ("< >", "volume of the Sonos speaker"),
    ("Space  p", "pause or resume"),
    ("f", "show or leave the music folder"),
    ("d", "show system audio, also during your own music"),
    ("n  b", "next, previous track"),
    ("← →  h l", "5 seconds back, forward"),
    ("v", "visualizer, full screen"),
    ("w", "wallpaper: neon particles, full screen"),
    ("?", "this help"),
    ("q", "stop and quit"),
    ("", "The whole computer plays through here, until you quit."),
];

const KEYS: [(&str, &str); 20] = [
    ("Enter", "play the selected track"),
    ("Space  p", "pause or resume"),
    ("n  b", "next, previous track"),
    ("← →  h l", "5 seconds back, forward"),
    ("H L", "30 seconds back, forward"),
    ("+ -", "volume of this computer"),
    ("> <", "volume of the Sonos speaker"),
    ("↑ ↓  k j", "move in the list"),
    ("PgUp PgDn", "move by 10"),
    ("g G", "first, last"),
    ("/", "filter by words; Esc clears"),
    ("o", "choose where to play"),
    ("v", "visualizer, full screen"),
    ("w", "wallpaper: neon particles, full screen"),
    ("f  Esc", "back to the main page"),
    ("d", "system audio: everything this computer plays"),
    ("s", "shuffle"),
    ("r", "repeat"),
    ("?", "this help"),
    ("q", "stop and quit"),
];

const VISUALIZER_KEYS: [(&str, &str); 21] = [
    ("← →", "previous, next scene; the mix goes on"),
    ("↑ ↓", "all scenes faster, slower"),
    ("t", "style: ascii, dots, blocks"),
    ("z", "zoom: fly into the scene, out of it, or off"),
    ("s", "all settings"),
    ("m", "mix: change scenes by time and gaps in the sound"),
    ("w", "to the wallpaper"),
    ("e", "which scenes are in the mix"),
    ("x", "add this scene to the mix, or remove it"),
    (
        "r",
        "render mode: balanced, quality, performance, lightweight",
    ),
    ("[ ]", "less, more reactivity of this scene"),
    ("{ }", "less, more reactivity of all scenes"),
    ("c", "next palette"),
    ("d", "system audio, or only our music"),
    ("i", "keep or hide the line at the bottom"),
    ("Space  p", "pause or resume"),
    ("n  b", "next, previous track"),
    ("+ -", "volume of this computer"),
    ("> <", "volume of the Sonos speaker"),
    ("v  Esc", "back"),
    ("q", "stop and quit"),
];

const WALLPAPER_KEYS: [(&str, &str); 21] = [
    ("← →", "previous, next look; the mix goes on"),
    ("↑ ↓", "zoom faster, slower"),
    ("s", "all settings"),
    ("g", "new pattern now"),
    ("x", "surprise: new patterns, colours and movement"),
    ("m", "mix: change by itself, by time and gaps in the sound"),
    ("o", "order of the mix: shuffle, in order, random"),
    ("a", "add this look to the mix, or remove it"),
    (
        "r",
        "render mode: balanced, quality, performance, lightweight",
    ),
    ("y", "symmetry, like a kaleidoscope"),
    ("c", "other colours"),
    ("t", "style: dots, blocks, ascii"),
    ("[ ]", "the shape reacts less, more to sound"),
    ("{ }", "the whole screen reacts less, more"),
    ("i", "keep or hide the line at the bottom"),
    ("Space  p", "pause or resume"),
    ("+ -", "volume of this computer"),
    ("> <", "volume of the Sonos speaker"),
    ("v", "to the visualizer"),
    ("w  Esc", "back"),
    ("q", "stop and quit"),
];

pub fn draw(app: &App, frame: &mut Frame) {
    LIGHT.set(app.is_light());
    let area = frame.area();
    if app.shows_visualizer() {
        draw_visualizer(app, frame, area);
        match app.mode {
            Mode::Help => draw_help(frame, area, &VISUALIZER_KEYS),
            Mode::Settings => draw_settings(app, frame, area),
            Mode::Scenes => draw_scenes(app, frame, area),
            _ => {}
        }
        return;
    }
    if app.shows_wallpaper() {
        draw_wallpaper(app, frame, area);
        match app.mode {
            Mode::Help => draw_help(frame, area, &WALLPAPER_KEYS),
            Mode::WallSettings => draw_wall_settings(app, frame, area),
            _ => {}
        }
        return;
    }
    // A small window keeps the list and gives up the picture.
    let picture = match area.height {
        0..14 => 0,
        14..20 => 2,
        20..30 => 5,
        _ => 8,
    };
    let home = app.page == Mode::Home;
    let (now, rest) = if home {
        let sliders = if app.on_speaker() { 2 } else { 1 };
        (Constraint::Min(3), Constraint::Length(sliders + 3))
    } else {
        (Constraint::Length(picture + 4), Constraint::Min(3))
    };
    let [header, now, list, footer] =
        Layout::vertical([Constraint::Length(1), now, rest, Constraint::Length(1)]).areas(area);
    draw_header(app, frame, header);
    draw_now(app, frame, now);
    if home {
        draw_home(app, frame, list);
    } else {
        draw_list(app, frame, list);
    }
    draw_footer(app, frame, footer);
    match app.mode {
        Mode::Outputs => draw_outputs(app, frame, area),
        Mode::Help if home => draw_help(frame, area, &HOME_KEYS),
        Mode::Help => draw_help(frame, area, &KEYS),
        Mode::Home
        | Mode::List
        | Mode::Filter
        | Mode::Visualizer
        | Mode::Settings
        | Mode::Scenes
        | Mode::Wallpaper
        | Mode::WallSettings => {}
    }
}

fn draw_visualizer(app: &App, frame: &mut Frame, area: Rect) {
    let canvas = app.show.canvas();
    let palette = app.show.settings.palette();
    // Fewer different colours mean much less to send to the terminal.
    let (lights, hues) = match app.show.settings.get(Knob::Colors, 0) {
        0 => (12.0, 40.0),
        1 => (4.0, 10.0),
        _ => (0.0, 0.0),
    };
    let paint = |light, hue| {
        shown(if app.is_light() {
            palette.on_light(light, hue)
        } else {
            palette.color(light, hue)
        })
    };
    let only = paint(0.8, 0.3);
    let art = app.show.art();
    if let Some(picture) = art {
        paint_light(picture, frame, area);
    }
    let plain = if art.is_none() { canvas.cells() } else { &[] };
    let buffer = frame.buffer_mut();
    // The window can have changed its size since the picture was made.
    for (row, cells) in plain.chunks(canvas.width().max(1)).enumerate() {
        for (column, cell) in cells.iter().enumerate() {
            let (x, y) = (area.x + column as u16, area.y + row as u16);
            let symbol = cell.symbol();
            if symbol != ' ' && x < area.right() && y < area.bottom() {
                let color = if lights > 0.0 {
                    let light = (cell.light * lights).round() / lights;
                    let hue = (cell.hue * hues).round() / hues;
                    paint(light, hue)
                } else {
                    only
                };
                buffer[(x, y)].set_char(symbol).set_fg(color);
            }
        }
    }
    if !app.shows_caption() || area.is_empty() {
        return;
    }
    let bottom = Rect {
        y: area.bottom() - 1,
        height: 1,
        ..area
    };
    let entry = app.show.entry();
    let mut line = vec![
        Span::styled(
            format!(" {} ", entry.name),
            Style::from(theme().accent).bold(),
        ),
        Span::styled(
            format!("{}/{}  ", app.show.scene() + 1, SCENES.len()),
            theme().dim,
        ),
    ];
    if let Some(message) = app.message() {
        let text = message.lines().collect::<Vec<_>>().join(" ");
        line.push(Span::styled(text, theme().warning));
    } else {
        let (kind, what) = source(app);
        line.push(Span::styled(format!("{kind}: "), theme().accent));
        line.push(Span::raw(what));
        let mix = app.mix().map(|when| format!("  mix {when}"));
        let look = format!("  {}{}", palette.name(), mix.unwrap_or_default());
        line.push(Span::styled(look, theme().dim));
    }
    let mut line = Line::from(line);
    let keys = if app.mix().is_some() {
        "<- -> skip, the mix goes on  m stop mix  ? keys "
    } else {
        "<- -> scene  s settings  m mix  ? keys "
    };
    let keys = Line::styled(keys, theme().dim);
    let mut room = usize::from(area.width).saturating_sub(line.width() + 2);
    frame.render_widget(Clear, bottom);
    if room >= keys.width() {
        room -= keys.width();
        let about = format!("  | {}", entry.about);
        if room >= about.len() {
            line.push_span(Span::styled(about, theme().dim));
        }
        frame.render_widget(keys.alignment(Alignment::Right), bottom);
        let left = Rect {
            width: line.width() as u16,
            ..bottom
        };
        return frame.render_widget(line, left);
    }
    frame.render_widget(line, bottom);
}

/// Paints characters that have their colours already.
fn paint_light((cells, width): (&[Glyph], usize), frame: &mut Frame, area: Rect) {
    // With 16 colours, a glow would be as bright as what it surrounds.
    let glows = theme().exact || many_colors();
    let buffer = frame.buffer_mut();
    // The window can have changed its size since the picture was made.
    for (row, cells) in cells.chunks(width.max(1)).enumerate() {
        for (column, cell) in cells.iter().enumerate() {
            let (x, y) = (area.x + column as u16, area.y + row as u16);
            if x >= area.right() || y >= area.bottom() {
                continue;
            }
            let place = &mut buffer[(x, y)];
            if cell.symbol != ' ' {
                place.set_char(cell.symbol).set_fg(shown(cell.ink));
            }
            if let Some(paper) = cell.paper {
                // Both halves of a block are part of the picture.
                let is_picture = cell.symbol == '▀';
                place.set_bg(if glows || is_picture {
                    shown(paper)
                } else {
                    Color::Black
                });
            }
        }
    }
}

fn draw_wallpaper(app: &App, frame: &mut Frame, area: Rect) {
    let settings = &app.wall.settings;
    paint_light(app.wall.picture(), frame, area);
    if !app.shows_caption() || area.is_empty() {
        return;
    }
    let bottom = Rect {
        y: area.bottom() - 1,
        height: 1,
        ..area
    };
    let look = settings.show(wallpaper::Knob::Look);
    let mut line = vec![Span::styled(
        format!(" wallpaper: {look}  "),
        Style::from(theme().accent).bold(),
    )];
    if let Some(message) = app.message() {
        let text = message.lines().collect::<Vec<_>>().join(" ");
        line.push(Span::styled(text, theme().warning));
    } else {
        let (kind, what) = source(app);
        line.push(Span::styled(format!("{kind}: "), theme().accent));
        line.push(Span::raw(what));
        line.push(Span::styled(
            {
                let mix = app.wall_mix().map(|when| format!("  mix {when}"));
                format!("  {}{}", app.wall.pattern(), mix.unwrap_or_default())
            },
            theme().dim,
        ));
    }
    let line = Line::from(line);
    let keys = Line::styled("<- -> look  s settings  x surprise  ? keys ", theme().dim);
    frame.render_widget(Clear, bottom);
    if line.width() + keys.width() + 2 <= usize::from(area.width) {
        frame.render_widget(keys.alignment(Alignment::Right), bottom);
    }
    let width = (line.width() as u16).min(area.width);
    frame.render_widget(line, Rect { width, ..bottom });
}

fn draw_wall_settings(app: &App, frame: &mut Frame, area: Rect) {
    let settings = &app.wall.settings;
    let specs = &wallpaper::SPECS;
    let headings = specs.iter().filter(|spec| spec.heading.is_some()).count();
    let [list, note] = side(frame, area, "Wallpaper", specs.len() + headings, 4);
    let (mut rows, mut selected) = (Vec::new(), 0);
    for (index, spec) in specs.iter().enumerate() {
        if let Some(heading) = spec.heading {
            rows.push(ListItem::new(Line::styled(heading, theme().accent)));
        }
        if index == app.wall_knob {
            selected = rows.len();
        }
        let part = settings.slider(spec.knob);
        rows.push(setting(spec.label, part, settings.show(spec.knob)));
    }
    let rows = List::new(rows).highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    let mut state = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(rows, list, &mut state);
    let about = specs.get(app.wall_knob).map_or("", |spec| spec.about);
    let [about_area, keys_area] =
        Layout::vertical([Constraint::Length(2), Constraint::Length(2)]).areas(note);
    let about = Paragraph::new(about).wrap(Wrap { trim: true });
    frame.render_widget(about.style(theme().dim), about_area);
    let keys = vec![
        Line::raw("<- -> change  0 reset  R reset all"),
        Line::raw("g new pattern  x surprise  Esc close"),
    ];
    frame.render_widget(Paragraph::new(keys).style(theme().dim), keys_area);
}

/// One line of a settings panel, with a bar if it is a slider.
fn setting(label: &str, part: Option<f32>, value: String) -> ListItem<'static> {
    const LENGTH: usize = 12;
    let bar = part.map_or_else(
        || " ".repeat(LENGTH + 2),
        |part| {
            let full = ((part * LENGTH as f32).round() as usize).min(LENGTH);
            format!("[{}{}]", "#".repeat(full), "-".repeat(LENGTH - full))
        },
    );
    ListItem::new(Line::from(vec![
        Span::raw(format!(" {label:<17}")),
        Span::styled(bar, theme().accent),
        Span::raw(format!(" {value}")),
    ]))
}

/// A box at the right side, so that the effect can be seen at once: a list and
/// some lines below it.
fn side(frame: &mut Frame, area: Rect, title: &str, rows: usize, notes: u16) -> [Rect; 2] {
    let width = 48.min(area.width);
    let height = (rows as u16 + notes + 2).min(area.height.saturating_sub(1));
    let area = Rect {
        x: area.right() - width,
        y: area.y + (area.height.saturating_sub(1) - height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, area);
    let block = panel(Line::styled(format!(" {title} "), theme().accent));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    Layout::vertical([Constraint::Min(1), Constraint::Length(notes)]).areas(inner)
}

fn draw_scenes(app: &App, frame: &mut Frame, area: Rect) {
    let [list, note] = side(frame, area, "Scenes in the mix", SCENES.len(), 2);
    let rows = SCENES.iter().enumerate().map(|(scene, entry)| {
        let chosen = app.show.settings.is_on(Knob::InMix, scene);
        let here = if scene == app.show.scene() { '>' } else { ' ' };
        ListItem::new(Line::from(vec![
            Span::styled(if chosen { " [x]" } else { " [ ]" }, theme().accent),
            Span::raw(format!("{here}{:<12}", entry.name)),
            Span::styled(entry.about, theme().dim),
        ]))
    });
    let rows = List::new(rows).highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    let mut state = ListState::default().with_selected(Some(app.scene_row));
    frame.render_stateful_widget(rows, list, &mut state);
    let mix = app.mix().unwrap_or_else(|| "off, press m".into());
    let lines = vec![
        Line::raw(format!("The mix is {mix}")),
        Line::raw("Space add/remove  a all/none  Enter show"),
    ];
    frame.render_widget(Paragraph::new(lines).style(theme().dim), note);
}

fn draw_settings(app: &App, frame: &mut Frame, area: Rect) {
    // With a line for each of the six headings.
    let [list, note] = side(frame, area, "Settings", SPECS.len() + 6, 3);
    let (settings, scene) = (&app.show.settings, app.show.scene());
    let mut rows = Vec::new();
    let mut selected = 0;
    for (index, spec) in SPECS.iter().enumerate() {
        let heading = match spec.knob {
            Knob::Render => Some("Drawing".to_owned()),
            Knob::Style => Some("Style and zoom".into()),
            Knob::Mix => Some("Mix".into()),
            Knob::AllPace => Some("Speed".into()),
            Knob::All => Some("Reactivity to sound".into()),
            Knob::InMix => Some(format!("Only {}", app.show.entry().name)),
            _ => None,
        };
        if let Some(heading) = heading {
            rows.push(ListItem::new(Line::styled(heading, theme().accent)));
        }
        if index == app.knob {
            selected = rows.len();
        }
        let part = settings.slider(spec.knob, scene);
        rows.push(setting(spec.label, part, settings.show(spec.knob, scene)));
    }
    let rows = List::new(rows).highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    let mut state = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(rows, list, &mut state);
    let about = SPECS.get(app.knob).map_or("", |spec| spec.about);
    let keys = "<- -> change  0 reset  Tab scene  Esc close";
    let [about_area, keys_area] =
        Layout::vertical([Constraint::Length(2), Constraint::Length(1)]).areas(note);
    let about = Paragraph::new(about).wrap(Wrap { trim: true });
    frame.render_widget(about.style(theme().dim), about_area);
    frame.render_widget(Line::styled(keys, theme().dim), keys_area);
}

/// What is being shown: the name of the source, and what it is playing.
fn source(app: &App) -> (&'static str, String) {
    if app.wants_device() {
        let speaker = app.place().filter(|_| app.system.is_some());
        let place = match (speaker, &app.listening) {
            (Some(speaker), _) => speaker.name.clone(),
            (None, Some(output)) => output.clone(),
            (None, None) => "not available".into(),
        };
        let state = match app.system {
            Some(system @ (System::Connecting | System::Paused)) => behind(app, system),
            _ if app.listening.is_some() && app.silent => {
                " (silent, play something in any program)".into()
            }
            Some(system) => behind(app, system),
            None => app.device_delay.map_or_else(String::new, |_| {
                // Another program of ours, `stream-system`, feeds the speaker.
                behind(app, System::Playing)
            }),
        };
        return ("System audio", place + &state);
    }
    let Some(now) = &app.now else {
        return ("Music", "nothing is playing".into());
    };
    let what = match (now.paused, app.system) {
        (true, _) => format!("{} (paused)", now.label),
        (_, Some(system)) => format!("{}{}", now.label, behind(app, system)),
        _ => now.label.clone(),
    };
    ("Music", what)
}

/// How a speaker gets on.
fn behind(app: &App, system: System) -> String {
    match (system, app.device_delay) {
        (System::Connecting, _) => " (connecting)".into(),
        (System::Paused, _) => " (paused, Space resumes)".into(),
        (_, Some(delay)) => format!(" (the speaker is {:.1} s behind)", delay.as_secs_f64()),
        _ => " (measuring the speaker's delay)".into(),
    }
}

pub fn is_exact() -> bool {
    *EXACT
}

fn many_colors() -> bool {
    static MANY: LazyLock<bool> =
        LazyLock::new(|| std::env::var("TERM").is_ok_and(|term| term.contains("256")));
    *MANY
}

/// A colour as close as this terminal can get to it.
fn shown((r, g, b): (u8, u8, u8)) -> Color {
    if theme().exact {
        return Color::Rgb(r, g, b);
    }
    if many_colors() {
        // The cube of 6 x 6 x 6 colours, whose steps are 0, 95, 135, 175, 215, 255.
        let step = |part: u8| part.saturating_sub(35).div_ceil(40).min(5);
        return Color::Indexed(16 + 36 * step(r) + 6 * step(g) + step(b));
    }
    let bright = r.max(g).max(b);
    let on = |part: u8| u16::from(part) * 3 > u16::from(bright) * 2;
    match (on(r), on(g), on(b)) {
        (true, true, true) if LIGHT.get() => Color::Black,
        _ if bright < 70 => Color::DarkGray,
        (true, true, true) => Color::White,
        (true, true, false) => Color::Yellow,
        (true, false, true) => Color::Magenta,
        (false, true, true) => Color::Cyan,
        (true, false, false) => Color::Red,
        (false, true, false) => Color::Green,
        (false, false, _) => Color::Blue,
    }
}

fn panel(title: Line<'static>) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme().border)
        .padding(Padding::horizontal(1))
        .title(title)
}

fn draw_header(app: &App, frame: &mut Frame, area: Rect) {
    let left = Line::from(vec![
        Span::styled(" ♪ ", theme().accent),
        "ad-hoc-tunes".bold(),
    ]);
    let flag = |on: bool, text| {
        let style = if on { theme().accent } else { theme().border };
        Span::styled(text, style)
    };
    let place = app.place().map_or("no output", |choice| &choice.name);
    let mut volumes = String::new();
    // The main page has sliders for them.
    if app.page != Mode::Home {
        if let Some(volume) = app.computer_volume {
            volumes = format!("computer {}%  ", volume.percent);
        }
        if let Some(volume) = app.speaker_volume.filter(|_| app.on_speaker()) {
            volumes += &format!("speaker {volume}%  ");
        }
    }
    let right = Line::from(vec![
        flag(app.shuffle, "shuffle  "),
        flag(app.repeat, "repeat  "),
        Span::styled(volumes, theme().dim),
        Span::styled("▸ ", theme().accent),
        Span::raw(format!("{place} ")),
    ]);
    frame.render_widget(left, area);
    let width = (right.width() as u16).min(area.width.saturating_sub(16));
    let right_area = Rect {
        x: area.right() - width,
        width,
        ..area
    };
    frame.render_widget(right, right_area);
}

fn draw_now(app: &App, frame: &mut Frame, area: Rect) {
    let state = match &app.now {
        None if app.system == Some(System::Paused) => " System audio, paused ",
        _ if app.wants_device() => " System audio ",
        None => " Stopped ",
        Some(now) if now.paused => " Paused ",
        Some(_) => " Now playing ",
    };
    let block = panel(Line::styled(state, theme().accent));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [title, bars, progress] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(inner);
    if app.wants_device() {
        let (_, what) = source(app);
        frame.render_widget(Line::from(what.bold()), title);
        draw_bars(app, frame, bars);
        if let Some(now) = &app.now {
            draw_progress(now.position, now.length, now.paused, frame, progress);
        }
        return;
    }
    let Some(now) = &app.now else {
        return;
    };
    frame.render_widget(Line::from(now.label.as_str().bold()), title);
    draw_bars(app, frame, bars);
    draw_progress(now.position, now.length, now.paused, frame, progress);
}

fn draw_bars(app: &App, frame: &mut Frame, area: Rect) {
    if area.is_empty() {
        return;
    }
    // Two columns and a gap per bar if there is room, or fewer and wider bands.
    let step = if area.width >= 40 { 3 } else { 2 };
    let count = ((area.width + 1) / step).max(1) as usize;
    let buffer = frame.buffer_mut();
    for bar in 0..count {
        // Between two bands, their mixture; so any width gives a smooth shape.
        let at = bar as f32 / count.max(2) as f32 * (BANDS - 1) as f32;
        let (band, part) = (at as usize, at.fract());
        let next = app.bars[(band + 1).min(BANDS - 1)];
        let level = app.bars[band] * (1.0 - part) + next * part;
        let eighths = (level * f32::from(area.height) * 8.0).round() as u16;
        for row in 0..area.height {
            let filled = eighths.saturating_sub(row * 8).min(8);
            if filled == 0 {
                break;
            }
            let color = bar_color(f32::from(row) / f32::from(area.height.max(2) - 1));
            for column in 0..step - 1 {
                let x = area.x + bar as u16 * step + column;
                if x < area.right() {
                    buffer[(x, area.bottom() - 1 - row)]
                        .set_symbol(BLOCKS[filled as usize])
                        .set_fg(color);
                }
            }
        }
    }
}

fn bar_color(height: f32) -> Color {
    if !theme().exact {
        return match height {
            ..0.5 => Color::Blue,
            ..0.8 => Color::Cyan,
            _ => Color::Magenta,
        };
    }
    let mix = |low: u8, high: u8| {
        (f32::from(low) + (f32::from(high) - f32::from(low)) * height.clamp(0.0, 1.0)) as u8
    };
    let (low, high) = (theme().low, theme().high);
    Color::Rgb(mix(low.0, high.0), mix(low.1, high.1), mix(low.2, high.2))
}

fn draw_progress(
    position: Duration,
    length: Duration,
    paused: bool,
    frame: &mut Frame,
    area: Rect,
) {
    let (before, after) = (
        format!("{} ", show_time(position)),
        format!(" {}", show_time(length)),
    );
    let width = usize::from(area.width).saturating_sub(before.len() + after.len());
    let share = position.as_secs_f64() / length.as_secs_f64().max(0.001);
    let done = ((width as f64 * share) as usize).min(width.saturating_sub(1));
    let color = if paused {
        theme().warning
    } else {
        theme().accent
    };
    let knob = if width > 0 { "●" } else { "" };
    frame.render_widget(
        Line::from(vec![
            Span::raw(before),
            Span::styled("━".repeat(done), color),
            Span::styled(knob, color),
            Span::styled("─".repeat(width.saturating_sub(done + 1)), theme().border),
            Span::styled(after, theme().dim),
        ]),
        area,
    );
}

/// The controls of the main page: the output button and the volumes.
fn draw_home(app: &App, frame: &mut Frame, area: Rect) {
    let block = panel(Line::styled(" Sound ", theme().accent));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let output = app.place().map_or("none", |choice| &choice.name);
    let button = Line::from(vec![
        Span::raw(" "),
        Span::styled(
            format!(" Output: {output} ▾ "),
            Style::new().add_modifier(Modifier::REVERSED),
        ),
        Span::styled("  o", theme().dim),
    ]);
    let computer = app
        .computer_volume
        .map(|volume| (volume.percent, volume.muted));
    let mut lines = vec![
        button,
        slider("This computer", computer, "- +", inner.width),
    ];
    if app.on_speaker() {
        let name = app.place().map_or("Speaker", |choice| &choice.name);
        let speaker = app.speaker_volume.map(|volume| (volume, false));
        lines.push(slider(name, speaker, "< >", inner.width));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

/// A volume and whether it is muted, or `None` while it is not known.
fn slider<'a>(name: &str, volume: Option<(u8, bool)>, keys: &'a str, width: u16) -> Line<'a> {
    const NAME: usize = 18;
    let name: String = name.chars().take(NAME).collect();
    let text = match volume {
        None => "  ?".into(),
        Some((_, true)) => "muted".into(),
        Some((percent, false)) => format!("{percent}%"),
    };
    let length = usize::from(width).saturating_sub(NAME + 14).min(60);
    let percent = volume.map_or(0, |(percent, _)| usize::from(percent.min(100)));
    let full = (percent * length + 50) / 100;
    Line::from(vec![
        Span::raw(format!(" {name:<NAME$} ")),
        Span::styled("━".repeat(full), theme().accent),
        Span::styled("─".repeat(length - full), theme().border),
        Span::raw(format!(" {text:<6}")),
        Span::styled(keys, theme().dim),
    ])
}

fn draw_choices(app: &App, frame: &mut Frame, area: Rect) {
    let rows = app.outputs.iter().enumerate().map(|(index, choice)| {
        let mark = if app.is_current(index) { "● " } else { "  " };
        ListItem::new(Line::from(vec![
            Span::styled(mark, theme().accent),
            Span::raw(choice.name.as_str()),
            Span::styled(format!("  {}", choice.detail), theme().dim),
        ]))
    });
    let rows = List::new(rows).highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    let mut state = ListState::default().with_selected(Some(app.highlighted));
    frame.render_stateful_widget(rows, area, &mut state);
}

fn draw_list(app: &App, frame: &mut Frame, area: Rect) {
    let mut title = vec![Span::styled(format!(" {} ", app.title), theme().accent)];
    if app.filter.is_empty() {
        title.push(Span::styled(format!("{} ", app.items.len()), theme().dim));
    } else {
        let count = format!("{} of {} ", app.shown.len(), app.items.len());
        title.push(Span::styled(count, theme().dim));
    }
    let block = panel(Line::from(title));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if app.shown.is_empty() {
        let text = if app.folder == Folder::Reading {
            "Reading the folder..."
        } else if app.items.is_empty() {
            "No music here. Start with a folder: ad-hoc-tunes tui ~/Music"
        } else {
            "Nothing matches the filter."
        };
        let text = Paragraph::new(text).style(theme().dim);
        return frame.render_widget(text, inner);
    }

    // Only the visible rows are built, so a large collection costs nothing.
    let height = usize::from(inner.height);
    let last_start = app.shown.len().saturating_sub(height);
    let start = app.selected.saturating_sub(height / 2).min(last_start);
    let playing = app.now.as_ref().map(|now| now.index);
    let rows = app.shown.iter().skip(start).take(height).map(|index| {
        let item = &app.items[*index];
        let (mark, style) = match (playing == Some(*index), item.broken.is_some()) {
            (_, true) => (
                "✗ ",
                Style::from(theme().dim).add_modifier(Modifier::CROSSED_OUT),
            ),
            (true, _) => ("▶ ", Style::from(theme().accent).bold()),
            _ => ("  ", Style::default()),
        };
        let length = item.length.map(show_time).unwrap_or_default();
        let mut line = Line::from(vec![
            Span::styled(mark, style.remove_modifier(Modifier::CROSSED_OUT)),
            Span::styled(item.title.as_str(), style),
        ]);
        // The folder and the length stand on the right, if there is room.
        let width = usize::from(inner.width);
        let room = width.saturating_sub(line.width() + 9);
        let folder = Span::styled(item.folder.as_str(), theme().dim);
        let folder = if folder.width() + 2 <= room {
            folder
        } else {
            Span::raw("")
        };
        let gap = width.saturating_sub(line.width() + folder.width() + 9);
        line.push_span(" ".repeat(gap));
        line.push_span(folder);
        if width > 24 && line.width() + 9 <= width {
            line.push_span(Span::styled(format!("{length:>8} "), theme().dim));
        }
        ListItem::new(line)
    });
    let list = List::new(rows).highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    let mut state = ListState::default().with_selected(Some(app.selected - start));
    frame.render_stateful_widget(list, inner, &mut state);
    if app.shown.len() > height {
        let mut state = ScrollbarState::new(last_start + 1).position(start);
        let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(None)
            .thumb_symbol("┃")
            .style(theme().border);
        frame.render_stateful_widget(bar, area.inner(Margin::new(0, 1)), &mut state);
    }
}

fn draw_footer(app: &App, frame: &mut Frame, area: Rect) {
    let line = if app.mode == Mode::Filter {
        Line::from(vec![
            Span::styled(" / ", theme().accent),
            Span::raw(app.filter.as_str()),
            Span::styled("▏", theme().accent),
        ])
    } else if let Some(message) = app.message() {
        // A message can have several lines; the footer has one.
        let text = message.lines().collect::<Vec<_>>().join(" ");
        Line::styled(format!(" {text}"), theme().warning)
    } else {
        let mut spans = vec![Span::raw(" ")];
        let home: &[(&str, &str)] = &[
            ("o", "output"),
            ("+/-", "computer"),
            ("</>", "speaker"),
            ("space", "pause"),
            ("f", "folder"),
            ("v", "visualizer"),
            ("w", "wallpaper"),
            ("?", "help"),
            ("q", "quit"),
        ];
        let list: &[(&str, &str)] = &[
            ("space", "pause"),
            ("n/b", "next/back"),
            ("←/→", "seek"),
            ("+/-", "volume"),
            ("/", "filter"),
            ("f", "main page"),
            ("o", "output"),
            ("v", "visualizer"),
            ("w", "wallpaper"),
            ("?", "help"),
            ("q", "quit"),
        ];
        for (key, text) in if app.page == Mode::Home { home } else { list } {
            spans.push(Span::styled(*key, theme().accent));
            spans.push(Span::styled(format!(" {text}   "), theme().dim));
        }
        Line::from(spans)
    };
    frame.render_widget(line, area);
}

/// Clears a box in the middle and returns its inside.
fn dialog(frame: &mut Frame, area: Rect, title: &str, width: u16, height: u16) -> Rect {
    let area = area.centered(
        Constraint::Length(width.min(area.width)),
        Constraint::Length((height + 2).min(area.height)),
    );
    frame.render_widget(Clear, area);
    let block =
        panel(Line::styled(format!(" {title} "), theme().accent)).border_style(theme().accent);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

fn draw_outputs(app: &App, frame: &mut Frame, area: Rect) {
    let count = app.outputs.len() as u16;
    let inner = dialog(frame, area, "Output", 64, count + 2);
    let [list, note] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    draw_choices(app, frame, list);
    let text = if app.searching {
        "Looking for Sonos speakers..."
    } else {
        "Enter to choose, Esc to go back"
    };
    let text = Line::styled(text, theme().dim).alignment(Alignment::Right);
    frame.render_widget(text, note);
}

fn draw_help(frame: &mut Frame, area: Rect, keys: &[(&str, &str)]) {
    let inner = dialog(frame, area, "Keys", 72, keys.len() as u16);
    let lines: Vec<Line> = keys
        .iter()
        .map(|(key, text)| {
            Line::from(vec![
                Span::styled(format!("{key:<11}"), theme().accent),
                Span::raw(*text),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn show_time(time: Duration) -> String {
    let seconds = time.as_secs();
    match seconds / 3600 {
        0 => format!("{}:{:02}", seconds / 60, seconds % 60),
        hours => format!("{hours}:{:02}:{:02}", seconds / 60 % 60, seconds % 60),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::super::app::tests::{app, choose_speaker, press};
    use super::*;

    fn screen(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(app, frame)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn a_window_that_got_smaller_cuts_the_picture_and_wraps_nothing() {
        for keys in ["v", "w"] {
            let mut app = app(&["one.flac"]);
            press(&mut app, keys);
            let dt = std::time::Duration::from_millis(33);
            let sound = crate::visual::Sound::default();
            for _ in 0..60 {
                app.show.advance(dt, &sound, 90, 30);
                app.wall.advance(dt, &sound, 90, 30);
            }
            let big = screen(&app, 90, 30);
            let small = screen(&app, 40, 10);
            // The last line is the caption.
            for (big, small) in big.lines().zip(small.lines()).take(9) {
                // Each line begins and ends with a quotation mark.
                let part: String = big.chars().take(41).collect();
                assert_eq!(part.trim_end(), small.trim_end_matches('"').trim_end());
            }
        }
    }

    #[test]
    fn the_screen_shows_the_track_its_time_and_the_list() {
        let mut app = app(&["Jazz/Blue.flac", "Jazz/Green.flac"]);
        assert!(screen(&app, 80, 24).contains("System audio"));
        app.started(1, "Someone - Green".into(), Duration::from_secs(200));
        app.position(Duration::from_secs(65), false);
        app.levels(&[0.7; BANDS]);
        app.tick();
        let text = screen(&app, 80, 24);
        for part in [
            "Now playing",
            "▶ Someone - Green",
            "1:05 ━",
            "3:20",
            "Jazz",
            "█",
        ] {
            assert!(text.contains(part), "{part} is missing:\n{text}");
        }
    }

    #[test]
    fn every_size_and_dialog_can_be_drawn() {
        let files: Vec<String> = (0..200)
            .map(|n| format!("音楽/{n} 長い名前.flac"))
            .collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        for keys in [
            "", "G", "/9", "o", "?", "d", "v", "v?", "vs", "vsk", "vsjjjjjj", "ve", "vek", "f",
            "f?", "fo", "w", "ws", "w?", "fv",
        ] {
            let mut app = app(&files);
            app.started(5, "x".repeat(300), Duration::from_secs(9000));
            app.position(Duration::from_secs(9000), true);
            app.levels(&[1.0; BANDS]);
            app.tick();
            press(&mut app, keys);
            for width in [1, 2, 5, 17, 25, 40, 80, 300] {
                for height in [1, 2, 4, 9, 15, 24, 60] {
                    // Not always the size of the window, as while it is resized.
                    let sound = crate::visual::Sound::default();
                    app.show.advance(Duration::from_millis(33), &sound, 80, 24);
                    screen(&app, width, height);
                }
            }
        }
    }

    #[test]
    fn the_visualizer_fills_the_screen_and_its_caption_can_go() {
        let mut app = app(&["a.flac"]);
        press(&mut app, "v");
        app.listening = Some("speakers".into());
        app.silent = false;
        let sound = crate::visual::Sound::default();
        app.show.advance(Duration::from_millis(33), &sound, 100, 30);
        let text = screen(&app, 100, 30);
        assert!(text.contains("donut 1/25"), "{text}");
        assert!(text.contains("System audio: speakers"), "{text}");
        press(&mut app, "i");
        let text = screen(&app, 100, 30);
        assert!(!text.contains("donut"), "{text}");
        assert!(text.contains('@') || text.contains('#'), "{text}");
    }

    #[test]
    fn the_main_page_shows_the_output_button_and_both_volumes() {
        let mut app = app(&[]);
        press(&mut app, "f");
        app.computer_volume = Some(crate::output::Volume {
            percent: 65,
            muted: false,
        });
        let text = screen(&app, 90, 24);
        assert!(
            text.contains("Output: This computer") && text.contains("65%"),
            "{text}"
        );
        assert!(!text.contains("Play on") && !text.contains("default output"));
        press(&mut app, "o");
        assert!(screen(&app, 90, 24).contains("● This computer"));
        press(&mut app, "\x1b");
        choose_speaker(&mut app);
        app.speaker_volume = Some(22);
        app.system = Some(System::Playing);
        app.listening = Some("held".into());
        app.silent = false;
        app.device_delay = Some(Duration::from_millis(1240));
        app.computer_volume = None;
        let text = screen(&app, 90, 24);
        for part in [
            "Output: Gallery",
            "22%",
            "Gallery (the speaker is 1.2 s behind)",
            "?",
        ] {
            assert!(text.contains(part), "{part} is missing:\n{text}");
        }
    }

    #[test]
    fn a_light_terminal_gets_dark_ink_unless_the_setting_says_otherwise() {
        let mut app = app(&["a.flac"]);
        assert!(!app.is_light());
        app.terminal.light = true;
        assert!(app.is_light());
        app.show.settings.set(Knob::Background, 0, "dark");
        assert!(!app.is_light());
        app.show.settings.set(Knob::Background, 0, "light");
        app.terminal.light = false;
        assert!(app.is_light());
    }

    #[test]
    fn the_settings_show_every_slider_and_the_scene_behind() {
        let mut app = app(&["a.flac"]);
        press(&mut app, "vs}}");
        let sound = crate::visual::Sound::default();
        app.show.advance(Duration::from_millis(33), &sound, 110, 52);
        let text = screen(&app, 110, 52);
        // Changes are easy to miss without this.
        assert!(
            text.contains("Drawing") && text.contains("30 fps"),
            "{text}"
        );
        for spec in &SPECS {
            assert!(text.contains(spec.label.trim()), "{}:\n{text}", spec.label);
        }
        assert!(text.contains("[#######-----] 120%"), "{text}");
        assert!(text.contains("Only donut"), "{text}");
    }

    #[test]
    fn the_selected_row_is_always_visible() {
        let files: Vec<String> = (0..100).map(|n| format!("track{n:03}.flac")).collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let mut app = app(&files);
        for index in 0..100 {
            let text = screen(&app, 60, 16);
            assert!(
                text.contains(&format!("track{index:03}")),
                "{index}:\n{text}"
            );
            press(&mut app, "j");
        }
    }
}
