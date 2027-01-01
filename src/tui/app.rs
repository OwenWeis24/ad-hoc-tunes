//! The state behind the screen. Nothing here touches the terminal or the player.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Setup, order};
use crate::output::{Service, Sink, Volume};
use crate::player::{Input, Place, Plan};
use crate::sonos::{Household, Speaker};
use crate::visual::{BANDS, Knob, SCENES, SPECS, Show, Terminal};
use crate::wallpaper::{self, Wallpaper};

/// The line at the bottom of the visualizer hides after this long without a key.
const CAPTION_TIME: Duration = Duration::from_secs(5);
/// Bars rise at once and fall by this much per picture.
const FALL: f32 = 0.045;
const MESSAGE_TIME: Duration = Duration::from_secs(6);
const COMPUTER_STEP: i32 = 5;
/// Speakers can be loud: a slip of the finger must not hurt.
const SPEAKER_STEP: i32 = 2;
const STEP: Duration = Duration::from_secs(5);
const LONG_STEP: Duration = Duration::from_secs(30);
const PAGE: isize = 10;

pub struct Item {
    pub file: PathBuf,
    pub title: String,
    pub folder: String,
    pub length: Option<Duration>,
    /// Why it cannot be played.
    pub broken: Option<String>,
}

/// A place to play, as shown in the list of outputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    pub detail: String,
    pub place: Place,
}

impl Choice {
    pub fn computer(service: &Service) -> Self {
        Self {
            name: "This computer".into(),
            detail: "your usual output".into(),
            place: Place::Computer {
                service: service.clone(),
                sink: None,
            },
        }
    }

    pub fn sink(service: &Service, sink: Sink) -> Self {
        Self {
            name: sink.description,
            detail: sink.name.clone(),
            place: Place::Computer {
                service: service.clone(),
                sink: Some(sink.name),
            },
        }
    }

    /// `None` if the group has no coordinator to play on.
    pub fn speaker(speaker: &Speaker, home: &Household, port: u16) -> Option<Self> {
        let coordinator = home.coordinator(speaker)?;
        let group = home.grouped_with(speaker);
        let detail = match group[..] {
            [] => format!("Sonos at {}", speaker.address.ip()),
            _ => format!("Sonos, grouped with {}", group.join(", ")),
        };
        Some(Self {
            name: speaker.room.clone(),
            detail,
            place: Place::Speaker {
                udn: coordinator.udn.clone(),
                coordinator: coordinator.address,
                port,
            },
        })
    }
}

pub struct Now {
    pub index: usize,
    pub label: String,
    pub length: Duration,
    pub position: Duration,
    pub paused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Where the sound goes, and how loud.
    Home,
    /// The music folder.
    List,
    /// Typing the text to look for.
    Filter,
    Outputs,
    /// The full-screen visualizer.
    Visualizer,
    /// The visualizer with its settings beside it.
    Settings,
    /// The visualizer with the list of scenes for the mix beside it.
    Scenes,
    /// The full-screen wallpaper.
    Wallpaper,
    /// The wallpaper with its settings beside it.
    WallSettings,
    Help,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Quit,
    /// Play this file.
    Start {
        first: usize,
    },
    Send(Input),
    /// Play here from now on, whatever plays.
    Choose(Choice),
    /// Pause or resume the computer's sound on the speaker.
    PauseSystem,
    /// Read the music folder.
    OpenFolder,
    ComputerVolume(i32),
    SpeakerVolume(i32),
    /// Look for outputs and speakers.
    Search,
}

/// How the computer's sound gets on at the speaker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Connecting,
    Playing,
    Paused,
}

/// What is known about the music folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Folder {
    /// It has a name but was not looked at.
    Unread,
    Reading,
    Read,
}

pub struct App {
    /// The page behind everything else: `Home` or `List`.
    pub page: Mode,
    pub folder: Folder,
    /// While the computer's sound goes to a speaker.
    pub system: Option<System>,
    pub computer_volume: Option<Volume>,
    pub speaker_volume: Option<u8>,
    pub title: String,
    pub items: Vec<Item>,
    /// The items that match the filter.
    pub shown: Vec<usize>,
    /// Which of the shown items is selected.
    pub selected: usize,
    pub filter: String,
    pub mode: Mode,
    /// Where the help goes back to.
    pub behind_help: Mode,
    pub show: Show,
    pub wall: Wallpaper,
    /// The selected line of its settings.
    pub wall_knob: usize,
    pub wall_unsaved: bool,
    /// The terminal says that its background is light.
    pub terminal: Terminal,
    /// The selected line of the settings.
    pub knob: usize,
    /// Settings were changed and not saved yet.
    pub unsaved: bool,
    /// The highlighted scene in the list for the mix.
    pub scene_row: usize,
    /// How far a speaker that gets the device audio is behind.
    pub device_delay: Option<Duration>,
    /// The user wants to see everything the computer plays, not only our music.
    pub device: bool,
    /// The output whose sound is being shown, when that is device audio.
    pub listening: Option<String>,
    /// Nothing can be heard at the moment.
    pub silent: bool,
    last_key: Instant,
    /// The caption of the visualizer: `None` shows it for a moment after a key.
    pub caption: Option<bool>,
    pub now: Option<Now>,
    pub bars: [f32; BANDS],
    levels: [f32; BANDS],
    pub outputs: Vec<Choice>,
    output: Option<usize>,
    pub highlighted: usize,
    pub searching: bool,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: bool,
    message: Option<(String, Instant)>,
}

impl App {
    pub fn new(setup: Setup) -> Self {
        let items: Vec<Item> = setup.files.into_iter().map(item).collect();
        let (page, folder) = match setup.open {
            true => (Mode::List, Folder::Read),
            false => (Mode::Home, Folder::Unread),
        };
        let mode = match setup.visualizer {
            Some(_) => Mode::Visualizer,
            None if setup.wall.open => Mode::Wallpaper,
            None => page,
        };
        let show = Show::new(setup.visualizer.unwrap_or(0), setup.settings);
        let seed = RandomState::new().hash_one(0) as u32;
        Self {
            wall: Wallpaper::new(setup.wall.settings, seed),
            wall_knob: 0,
            wall_unsaved: false,
            page,
            folder,
            system: None,
            computer_volume: None,
            speaker_volume: None,
            title: setup.title,
            shown: (0..items.len()).collect(),
            items,
            selected: 0,
            filter: String::new(),
            mode,
            behind_help: page,
            show,
            terminal: Terminal::default(),
            knob: 0,
            unsaved: false,
            scene_row: 0,
            device_delay: None,
            device: false,
            listening: None,
            silent: true,
            last_key: Instant::now(),
            caption: None,
            now: None,
            bars: [0.0; BANDS],
            levels: [0.0; BANDS],
            output: setup.place.is_some().then_some(0),
            outputs: setup.place.into_iter().collect(),
            highlighted: 0,
            searching: false,
            volume: setup.volume,
            shuffle: setup.shuffle,
            repeat: setup.repeat,
            message: setup.notice.map(|text| (text, Instant::now())),
        }
    }

    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        self.items.iter().map(|item| &item.file)
    }

    pub fn plan(&self, first: usize) -> Plan {
        let (order, first) = order(self.items.len(), self.shuffle, first);
        Plan {
            files: self.files().cloned().collect(),
            order,
            first,
            repeat: self.repeat,
            volume: self.volume,
        }
    }

    pub fn place(&self) -> Option<&Choice> {
        self.outputs.get(self.output?)
    }

    /// The speaker that gets the sound of this computer.
    pub fn speaker(&self) -> Option<&Place> {
        let place = &self.place()?.place;
        matches!(place, Place::Speaker { .. }).then_some(place)
    }

    pub fn on_speaker(&self) -> bool {
        self.speaker().is_some()
    }

    /// The speaker is no use: the sound belongs to the computer again.
    pub fn back_to_computer(&mut self) {
        self.system = None;
        self.output = self
            .outputs
            .iter()
            .position(|choice| matches!(choice.place, Place::Computer { .. }));
    }

    pub fn folder_read(&mut self, files: Vec<PathBuf>) {
        self.items = files.into_iter().map(item).collect();
        self.folder = Folder::Read;
        self.set_filter(String::new());
    }

    pub fn is_current(&self, output: usize) -> bool {
        self.output == Some(output)
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|(text, _)| text.as_str())
    }

    pub fn say(&mut self, text: String) {
        self.message = Some((text, Instant::now()));
    }

    // What the player and the search report.

    pub fn started(&mut self, index: usize, label: String, length: Duration) {
        // The selection follows the music unless the user has moved it away.
        let followed = match &self.now {
            Some(now) => self.selection() == Some(now.index),
            None => false,
        };
        if followed && let Some(row) = self.shown.iter().position(|item| *item == index) {
            self.selected = row;
        }
        self.known(index, label.clone(), length);
        self.now = Some(Now {
            index,
            label,
            length,
            position: Duration::ZERO,
            paused: false,
        });
    }

    pub fn known(&mut self, index: usize, label: String, length: Duration) {
        if let Some(item) = self.items.get_mut(index) {
            item.title = label;
            item.length = Some(length);
        }
    }

    pub fn broken(&mut self, index: usize, reason: String) {
        if let Some(item) = self.items.get_mut(index) {
            item.broken = Some(reason);
        }
    }

    pub fn levels(&mut self, levels: &[f32; BANDS]) {
        self.levels = *levels;
    }

    pub fn position(&mut self, position: Duration, paused: bool) {
        if let Some(now) = &mut self.now {
            now.position = position.min(now.length);
            now.paused = paused;
        }
    }

    pub fn ended(&mut self, error: Option<String>) {
        self.now = None;
        if let Some(error) = error {
            self.say(error);
        }
    }

    pub fn computer(&mut self, service: &Service, sinks: Vec<Sink>) {
        self.found(Choice::computer(service));
        for sink in sinks {
            self.found(Choice::sink(service, sink));
        }
        // Nothing could be played before; now it can.
        if self.output.is_none() {
            self.back_to_computer();
        }
    }

    pub fn found(&mut self, choice: Choice) {
        match self
            .outputs
            .iter_mut()
            .find(|old| old.place == choice.place)
        {
            // Rooms of one group share a coordinator, so they share a place.
            Some(old) if matches!(old.place, Place::Speaker { .. }) && old.name != choice.name => {
                if !old.name.split(" + ").any(|name| name == choice.name) {
                    old.name = format!("{} + {}", old.name, choice.name);
                }
            }
            Some(old) => *old = choice,
            None => self.outputs.push(choice),
        }
    }

    pub fn is_light(&self) -> bool {
        match self.show.settings.get(Knob::Background, 0) {
            0 => self.terminal.light,
            setting => setting == 2,
        }
    }

    /// What pictures are drawn on.
    pub fn backdrop(&self) -> Terminal {
        let light = self.is_light();
        // If the settings say otherwise, the terminal did not tell the truth.
        let color = self.terminal.color.filter(|_| light == self.terminal.light);
        Terminal { light, color }
    }

    /// The mode, or the one behind the help.
    fn shown_mode(&self) -> Mode {
        match self.mode {
            Mode::Help => self.behind_help,
            mode => mode,
        }
    }

    pub fn shows_visualizer(&self) -> bool {
        matches!(
            self.shown_mode(),
            Mode::Visualizer | Mode::Settings | Mode::Scenes
        )
    }

    pub fn shows_wallpaper(&self) -> bool {
        matches!(self.shown_mode(), Mode::Wallpaper | Mode::WallSettings)
    }

    /// Whether to show the system audio, which is everything that the computer
    /// plays. There is always something to show: without our own music, this.
    pub fn wants_device(&self) -> bool {
        self.device || self.now.is_none()
    }

    /// Whether to record the system audio. On a speaker also for our own music,
    /// because only that can be held back until the speaker plays it.
    pub fn hears_device(&self) -> bool {
        self.wants_device() || self.on_speaker()
    }

    pub fn shows_caption(&self) -> bool {
        self.caption
            .unwrap_or_else(|| self.last_key.elapsed() < CAPTION_TIME || self.message.is_some())
    }

    /// Called once per picture.
    pub fn tick(&mut self) {
        for (bar, level) in self.bars.iter_mut().zip(self.levels) {
            *bar = level.max(*bar - FALL);
        }
        if self
            .message
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > MESSAGE_TIME)
        {
            self.message = None;
        }
    }

    // What the user does.

    pub fn key(&mut self, mut key: KeyEvent) -> Action {
        // A terminal sends the same for Alt with a key as for Esc and then the
        // key. No command uses Alt, so it was Esc.
        if key.modifiers.contains(KeyModifiers::ALT) {
            key.modifiers.remove(KeyModifiers::ALT);
            self.key(KeyEvent::from(KeyCode::Esc));
        }
        self.last_key = Instant::now();
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && key.code == KeyCode::Char('c') {
            return Action::Quit;
        }
        match self.mode {
            Mode::Home => self.home_key(key.code, control),
            Mode::List => self.list_key(key, control),
            Mode::Filter => self.filter_key(key.code, control),
            Mode::Outputs => self.outputs_key(key.code),
            Mode::Visualizer => self.visualizer_key(key.code, control),
            Mode::Settings => self.settings_key(key, control),
            Mode::Scenes => self.scenes_key(key.code, control),
            Mode::Wallpaper => self.wallpaper_key(key.code, control),
            Mode::WallSettings => self.wall_settings_key(key, control),
            Mode::Help => {
                self.mode = self.behind_help;
                Action::None
            }
        }
    }

    fn list_key(&mut self, key: KeyEvent, control: bool) -> Action {
        let jump = if key.modifiers.contains(KeyModifiers::SHIFT) {
            LONG_STEP
        } else {
            STEP
        };
        match key.code {
            KeyCode::Char('d') if control => self.select(PAGE),
            KeyCode::Char('u') if control => self.select(-PAGE),
            // Other combinations belong to the terminal or the system.
            _ if control => {}
            KeyCode::Esc if !self.filter.is_empty() => self.set_filter(String::new()),
            KeyCode::Down | KeyCode::Char('j') => self.select(1),
            KeyCode::Up | KeyCode::Char('k') => self.select(-1),
            KeyCode::PageDown => self.select(PAGE),
            KeyCode::PageUp => self.select(-PAGE),
            KeyCode::Home | KeyCode::Char('g') => self.selected = 0,
            KeyCode::End | KeyCode::Char('G') => {
                self.selected = self.shown.len().saturating_sub(1);
            }
            KeyCode::Enter => return self.play_selected(),
            KeyCode::Char(' ') if self.now.is_none() => return self.play_selected(),
            KeyCode::Right | KeyCode::Char('l') => return Action::Send(Input::Forward(jump)),
            KeyCode::Left | KeyCode::Char('h') => return Action::Send(Input::Back(jump)),
            KeyCode::Char('L') => return Action::Send(Input::Forward(LONG_STEP)),
            KeyCode::Char('H') => return Action::Send(Input::Back(LONG_STEP)),
            KeyCode::Char('s') => {
                self.shuffle = !self.shuffle;
                let current = self.now.as_ref().map_or(0, |now| now.index);
                let (order, _) = order(self.items.len(), self.shuffle, current);
                return Action::Send(Input::Order(order));
            }
            KeyCode::Char('r') => {
                self.repeat = !self.repeat;
                return Action::Send(Input::Repeat(self.repeat));
            }
            KeyCode::Char('/') => self.mode = Mode::Filter,
            KeyCode::Char('o') => {
                self.mode = Mode::Outputs;
                self.highlighted = self.output.unwrap_or(0);
                return Action::Search;
            }
            KeyCode::Char('f') | KeyCode::Esc => {
                self.page = Mode::Home;
                self.mode = Mode::Home;
            }
            other => return self.common_key(other),
        }
        Action::None
    }

    fn home_key(&mut self, key: KeyCode, control: bool) -> Action {
        match key {
            _ if control => {}
            KeyCode::Enter | KeyCode::Char('o') => {
                self.mode = Mode::Outputs;
                self.highlighted = self.output.unwrap_or(0);
                return Action::Search;
            }
            KeyCode::Right | KeyCode::Char('l') => return Action::Send(Input::Forward(STEP)),
            KeyCode::Left | KeyCode::Char('h') => return Action::Send(Input::Back(STEP)),
            KeyCode::Char('f') => {
                self.page = Mode::List;
                self.mode = Mode::List;
                if self.folder == Folder::Unread {
                    self.folder = Folder::Reading;
                    return Action::OpenFolder;
                }
            }
            other => return self.common_key(other),
        }
        Action::None
    }

    fn highlight(&mut self, by: isize) {
        let last = self.outputs.len().saturating_sub(1);
        self.highlighted = self.highlighted.saturating_add_signed(by).min(last);
    }

    /// Plays on the highlighted output from now on.
    fn choose(&mut self) -> Action {
        let Some(choice) = self.outputs.get(self.highlighted) else {
            return Action::Search;
        };
        let choice = choice.clone();
        self.output = Some(self.highlighted);
        self.say(match (&choice.place, &self.now) {
            (_, Some(_)) => format!("The music moves to {}", choice.name),
            (Place::Speaker { .. }, None) => {
                format!("Everything this computer plays goes to {}", choice.name)
            }
            (Place::Computer { .. }, None) => {
                format!("Everything this computer plays is heard on {}", choice.name)
            }
        });
        Action::Choose(choice)
    }

    /// Keys that do the same in the list and in the visualizer.
    fn common_key(&mut self, key: KeyCode) -> Action {
        match key {
            KeyCode::Char('q') => Action::Quit,
            KeyCode::Char('v') => {
                self.mode = Mode::Visualizer;
                Action::None
            }
            KeyCode::Char('w') => {
                self.mode = Mode::Wallpaper;
                Action::None
            }
            KeyCode::Char(' ' | 'p') if self.now.is_some() => Action::Send(Input::PauseOrResume),
            KeyCode::Char(' ' | 'p') if self.on_speaker() => Action::PauseSystem,
            KeyCode::Char(' ' | 'p') => {
                self.say("Pause it in the program that plays, or press f for your music".into());
                Action::None
            }
            KeyCode::Char('n') => Action::Send(Input::Next),
            KeyCode::Char('b') => Action::Send(Input::Previous),
            KeyCode::Char('+' | '=') => Action::ComputerVolume(COMPUTER_STEP),
            KeyCode::Char('-') => Action::ComputerVolume(-COMPUTER_STEP),
            KeyCode::Char('>' | '.') if self.on_speaker() => Action::SpeakerVolume(SPEAKER_STEP),
            KeyCode::Char('<' | ',') if self.on_speaker() => Action::SpeakerVolume(-SPEAKER_STEP),
            KeyCode::Char('>' | '.' | '<' | ',') => {
                self.say("These are for a Sonos speaker. Choose one first.".into());
                Action::None
            }
            KeyCode::Char('d') => {
                self.toggle_device();
                Action::None
            }
            KeyCode::Char('?') => {
                self.behind_help = self.mode;
                self.mode = Mode::Help;
                Action::None
            }
            _ => Action::None,
        }
    }

    fn toggle_device(&mut self) {
        self.device = !self.device;
        let text = if self.device {
            "System audio: everything this computer plays"
        } else if self.now.is_some() {
            "Music: only what plays here"
        } else if self.wants_device() {
            "Still system audio, because no music is playing here"
        } else {
            "System audio is off"
        };
        self.say(text.into());
    }

    fn wallpaper_key(&mut self, key: KeyCode, control: bool) -> Action {
        use wallpaper::Knob;
        match key {
            _ if control => {}
            KeyCode::Esc | KeyCode::Char('w') => self.mode = self.page,
            KeyCode::Right | KeyCode::Char('l') => self.wall_go(1),
            KeyCode::Left | KeyCode::Char('h') => self.wall_go(-1),
            KeyCode::Up | KeyCode::Char('k') => self.wall_adjust(Knob::Zoom, 1),
            KeyCode::Down | KeyCode::Char('j') => self.wall_adjust(Knob::Zoom, -1),
            KeyCode::Char('s') => self.mode = Mode::WallSettings,
            KeyCode::Char('i') => self.caption = Some(!self.shows_caption()),
            other => return self.wall_look_key(other),
        }
        Action::None
    }

    /// Keys for the look of the wallpaper, also while its settings are open.
    fn wall_look_key(&mut self, key: KeyCode) -> Action {
        use wallpaper::Knob;
        match key {
            KeyCode::Char('g') => {
                self.wall.change();
                self.say(format!("New pattern: {}", self.wall.pattern()));
            }
            KeyCode::Char('x') => {
                self.wall.surprise();
                self.wall_unsaved = true;
                self.say("Everything new. x again for another one, <- -> for the looks".into());
            }
            KeyCode::Char('y') => self.wall_adjust(Knob::Symmetry, 1),
            KeyCode::Char('r') => {
                self.wall_adjust(Knob::Render, 1);
                let settings = &self.wall.settings;
                self.say(format!(
                    "Render mode {}: {}, {} detail, {} colours",
                    settings.show(Knob::Render),
                    settings.show(Knob::Frames),
                    settings.show(Knob::Detail),
                    settings.show(Knob::Colors),
                ));
            }
            KeyCode::Char('m') => {
                self.wall_adjust(Knob::Mix, 1);
                let text = self.wall_mix().map_or_else(
                    || "Mix off: this wallpaper stays until you change it".into(),
                    |when| format!("Mix: {when}"),
                );
                self.say(text);
            }
            KeyCode::Char('o') => {
                self.wall_adjust(Knob::MixOrder, 1);
            }
            KeyCode::Char('a') => {
                let knob = self.wall.settings.membership();
                self.wall_adjust(knob, 1);
                let state = if self.wall.settings.is_on(knob) {
                    "is in the mix"
                } else {
                    "is not in the mix any more"
                };
                let look = self.wall.settings.show(Knob::Look);
                self.say(format!("{look} {state}"));
            }
            KeyCode::Char('c') => self.wall_adjust(Knob::Hue, 3),
            KeyCode::Char('t') => self.wall_adjust(Knob::Style, 1),
            KeyCode::Char('[') => self.wall_adjust(Knob::Shape, -1),
            KeyCode::Char(']') => self.wall_adjust(Knob::Shape, 1),
            KeyCode::Char('{') => self.wall_adjust(Knob::Screen, -1),
            KeyCode::Char('}') => self.wall_adjust(Knob::Screen, 1),
            other => return self.common_key(other),
        }
        Action::None
    }

    /// The next or previous wallpaper: of the mix if that is on, else of the looks.
    fn wall_go(&mut self, steps: i32) {
        if self.wall.settings.is_on(wallpaper::Knob::Mix) {
            if steps > 0 {
                self.wall.next();
            } else {
                self.wall.back();
            }
        } else {
            self.wall_adjust(wallpaper::Knob::Look, steps);
        }
    }

    /// When the mix of wallpapers goes on, if it is on.
    pub fn wall_mix(&self) -> Option<String> {
        use wallpaper::Knob;
        let settings = &self.wall.settings;
        let set = |knob| settings.is_on(knob).then(|| settings.show(knob));
        let order = settings.show(Knob::MixOrder);
        let when = signals(set(Knob::MixEvery), set(Knob::MixGap));
        settings
            .is_on(Knob::Mix)
            .then(|| format!("{order}, {when}"))
    }

    fn wall_adjust(&mut self, knob: wallpaper::Knob, steps: i32) {
        use wallpaper::Knob;
        self.wall.settings.adjust(knob, steps);
        self.wall_unsaved = true;
        if matches!(knob, Knob::Look | Knob::Pattern) {
            self.wall.change();
        }
        let label = match knob {
            Knob::Shape => "Shape reacts to sound",
            Knob::Screen => "Screen reacts to sound",
            knob => wallpaper::SPECS[knob as usize].label.trim(),
        };
        self.say(format!("{label}: {}", self.wall.settings.show(knob)));
    }

    fn wall_settings_key(&mut self, key: KeyEvent, control: bool) -> Action {
        let count = wallpaper::SPECS.len();
        let knob = wallpaper::SPECS[self.wall_knob % count].knob;
        let steps = if key.modifiers.contains(KeyModifiers::SHIFT) {
            5
        } else {
            1
        };
        match key.code {
            _ if control => {}
            KeyCode::Esc | KeyCode::Char('s') => self.mode = Mode::Wallpaper,
            KeyCode::Down | KeyCode::Char('j') => self.wall_knob = (self.wall_knob + 1) % count,
            KeyCode::Up | KeyCode::Char('k') => {
                self.wall_knob = (self.wall_knob + count - 1) % count;
            }
            KeyCode::Right | KeyCode::Char('l') => self.wall_adjust(knob, steps),
            KeyCode::Left | KeyCode::Char('h') => self.wall_adjust(knob, -steps),
            KeyCode::Char('L') => self.wall_adjust(knob, 5),
            KeyCode::Char('H') => self.wall_adjust(knob, -5),
            KeyCode::Enter => self.wall_adjust(knob, 1),
            KeyCode::Char('0') | KeyCode::Backspace | KeyCode::Delete => {
                self.wall.settings.reset(knob);
                self.wall_unsaved = true;
            }
            KeyCode::Char('R') => {
                self.wall.settings = wallpaper::Settings::default();
                self.wall.change();
                self.wall_unsaved = true;
                self.say("All settings are as they were at first".into());
            }
            other => return self.wall_look_key(other),
        }
        Action::None
    }

    fn visualizer_key(&mut self, key: KeyCode, control: bool) -> Action {
        let before = self.show.scene();
        match key {
            _ if control => {}
            KeyCode::Esc | KeyCode::Char('v') => self.mode = self.page,
            KeyCode::Right | KeyCode::Tab | KeyCode::Enter | KeyCode::Char('l') => {
                self.show.next();
            }
            KeyCode::Left | KeyCode::BackTab | KeyCode::Char('h') => self.show.back(),
            KeyCode::Up | KeyCode::Char('k') => self.change_pace(1),
            KeyCode::Down | KeyCode::Char('j') => self.change_pace(-1),
            KeyCode::Char('s') => self.mode = Mode::Settings,
            KeyCode::Char('i') => self.caption = Some(!self.shows_caption()),
            other => return self.look_key(other),
        }
        let skip = matches!(key, KeyCode::Right | KeyCode::Left);
        if skip && !control && self.show.scene() == before {
            self.say("Only this scene is in the mix. Press e to add others.".into());
        }
        Action::None
    }

    fn change_pace(&mut self, steps: i32) {
        self.adjust(Knob::AllPace, steps, false);
        let pace = self.show.settings.show(Knob::AllPace, 0);
        self.say(format!("Speed of all scenes: {pace}"));
    }

    /// Settings with a key of their own, in the visualizer and its panel.
    fn look_key(&mut self, key: KeyCode) -> Action {
        match key {
            KeyCode::Char('c') => self.adjust(Knob::Palette, 1, true),
            KeyCode::Char('m') => {
                self.adjust(Knob::Mix, 1, true);
                let text = self.mix().map_or_else(
                    || "Mix off: the scene stays until you change it".into(),
                    |when| format!("Mix: {when}"),
                );
                self.say(text);
            }
            KeyCode::Char('r') => {
                self.adjust(Knob::Render, 1, true);
                let settings = &self.show.settings;
                self.say(format!(
                    "Render mode {}: {}, {} detail, {} colours",
                    settings.show(Knob::Render, 0),
                    settings.show(Knob::Frames, 0),
                    settings.show(Knob::Detail, 0),
                    settings.show(Knob::Colors, 0),
                ));
            }
            KeyCode::Char('t') => {
                self.adjust(Knob::Style, 1, true);
                self.say(format!(
                    "Style: {}",
                    self.show.settings.show(Knob::Style, 0)
                ));
            }
            KeyCode::Char('z') => {
                self.adjust(Knob::Zoom, 1, true);
                self.say(format!("Zoom: {}", self.show.settings.show(Knob::Zoom, 0)));
            }
            KeyCode::Char('x') => self.toggle_in_mix(self.show.scene()),
            KeyCode::Char('e') => {
                self.scene_row = self.show.scene();
                self.mode = Mode::Scenes;
            }
            KeyCode::Char('[') => self.adjust_and_say(Knob::Scene, -1),
            KeyCode::Char(']') => self.adjust_and_say(Knob::Scene, 1),
            KeyCode::Char('{') => self.adjust_and_say(Knob::All, -1),
            KeyCode::Char('}') => self.adjust_and_say(Knob::All, 1),
            other => return self.common_key(other),
        }
        Action::None
    }

    fn settings_key(&mut self, key: KeyEvent, control: bool) -> Action {
        let knob = SPECS[self.knob.min(SPECS.len() - 1)].knob;
        let steps = if key.modifiers.contains(KeyModifiers::SHIFT) {
            5
        } else {
            1
        };
        match key.code {
            _ if control => {}
            KeyCode::Esc | KeyCode::Char('s') => self.mode = Mode::Visualizer,
            KeyCode::Down | KeyCode::Char('j') => self.knob = (self.knob + 1) % SPECS.len(),
            KeyCode::Up | KeyCode::Char('k') => {
                self.knob = (self.knob + SPECS.len() - 1) % SPECS.len();
            }
            KeyCode::Right | KeyCode::Char('l') => self.adjust(knob, steps, true),
            KeyCode::Left | KeyCode::Char('h') => self.adjust(knob, -steps, true),
            KeyCode::Char('L') => self.adjust(knob, 5, true),
            KeyCode::Char('H') => self.adjust(knob, -5, true),
            KeyCode::Enter => self.adjust(knob, 1, true),
            KeyCode::Char('0') | KeyCode::Backspace | KeyCode::Delete => {
                self.show.settings.reset(knob, self.show.scene());
                self.unsaved = true;
            }
            KeyCode::Tab => self.show.next(),
            KeyCode::BackTab => self.show.back(),
            other => return self.look_key(other),
        }
        Action::None
    }

    fn scenes_key(&mut self, key: KeyCode, control: bool) -> Action {
        let count = SCENES.len();
        match key {
            _ if control => {}
            KeyCode::Esc | KeyCode::Char('e') => self.mode = Mode::Visualizer,
            KeyCode::Down | KeyCode::Char('j') => self.scene_row = (self.scene_row + 1) % count,
            KeyCode::Up | KeyCode::Char('k') => {
                self.scene_row = (self.scene_row + count - 1) % count;
            }
            KeyCode::Char(' ' | 'x') => self.toggle_in_mix(self.scene_row),
            KeyCode::Char('a') => {
                let settings = &mut self.show.settings;
                let all = (0..count).all(|scene| settings.is_on(Knob::InMix, scene));
                for scene in 0..count {
                    settings.set(Knob::InMix, scene, if all { "off" } else { "on" });
                }
                self.unsaved = true;
            }
            KeyCode::Enter => self.show.show(self.scene_row),
            other => return self.look_key(other),
        }
        Action::None
    }

    fn toggle_in_mix(&mut self, scene: usize) {
        self.show.settings.adjust(Knob::InMix, scene, 1, true);
        self.unsaved = true;
        let settings = &self.show.settings;
        let state = if settings.is_on(Knob::InMix, scene) {
            "added to"
        } else {
            "removed from"
        };
        let chosen = (0..SCENES.len()).filter(|n| settings.is_on(Knob::InMix, *n));
        let count = match chosen.count() {
            0 => "none is left, so it shows all".into(),
            count => format!("{count} scenes"),
        };
        self.say(format!("{} {state} the mix: {count}", SCENES[scene].name));
    }

    fn adjust(&mut self, knob: Knob, steps: i32, around: bool) {
        let scene = self.show.scene();
        self.show.settings.adjust(knob, scene, steps, around);
        self.unsaved = true;
    }

    fn adjust_and_say(&mut self, knob: Knob, steps: i32) {
        self.adjust(knob, steps, false);
        let value = self.show.settings.show(knob, self.show.scene());
        let whose = match knob {
            Knob::All => "all scenes",
            _ => self.show.entry().name,
        };
        self.say(format!("Reactivity of {whose}: {value}"));
    }

    /// When the mix changes the scene, or `None` if it is off.
    pub fn mix(&self) -> Option<String> {
        let settings = &self.show.settings;
        if !settings.is_on(Knob::Mix, 0) {
            return None;
        }
        let set = |knob| settings.is_on(knob, 0).then(|| settings.show(knob, 0));
        Some(signals(set(Knob::Every), set(Knob::Gap)))
    }

    fn filter_key(&mut self, key: KeyCode, control: bool) -> Action {
        let mut filter = self.filter.clone();
        match key {
            KeyCode::Enter => self.mode = Mode::List,
            KeyCode::Esc => {
                self.mode = Mode::List;
                self.set_filter(String::new());
            }
            KeyCode::Down => self.select(1),
            KeyCode::Up => self.select(-1),
            KeyCode::Char('u') if control => self.set_filter(String::new()),
            KeyCode::Backspace => {
                filter.pop();
                self.set_filter(filter);
            }
            KeyCode::Char(c) if !control => {
                filter.push(c);
                self.set_filter(filter);
            }
            _ => {}
        }
        Action::None
    }

    fn outputs_key(&mut self, key: KeyCode) -> Action {
        match key {
            KeyCode::Down | KeyCode::Char('j') => self.highlight(1),
            KeyCode::Up | KeyCode::Char('k') => self.highlight(-1),
            KeyCode::Enter => {
                self.mode = self.page;
                return self.choose();
            }
            KeyCode::Esc | KeyCode::Char('q' | 'o') => self.mode = self.page,
            _ => {}
        }
        Action::None
    }

    pub fn play_selected(&mut self) -> Action {
        let Some(first) = self.selection() else {
            return Action::None;
        };
        match &self.items[first].broken {
            Some(reason) => {
                self.say(format!("Cannot play {}: {reason}", self.items[first].title));
                Action::None
            }
            None => Action::Start { first },
        }
    }

    /// The item under the cursor.
    pub fn selection(&self) -> Option<usize> {
        self.shown.get(self.selected).copied()
    }

    fn select(&mut self, by: isize) {
        let last = self.shown.len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(by).min(last);
    }

    /// Every word must occur in the title or the folder. The selected item stays
    /// selected if it is still there.
    fn set_filter(&mut self, filter: String) {
        let selected = self.selection();
        self.filter = filter;
        let words: Vec<String> = self
            .filter
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        self.shown = (0..self.items.len())
            .filter(|index| {
                let item = &self.items[*index];
                let text = format!("{} {} ", item.folder, item.title).to_lowercase()
                    + &item.file.to_string_lossy().to_lowercase();
                words.iter().all(|word| text.contains(word))
            })
            .collect();
        self.selected = selected
            .and_then(|index| self.shown.iter().position(|item| *item == index))
            .unwrap_or(0);
    }
}

fn item(file: PathBuf) -> Item {
    let text = |part: Option<&std::ffi::OsStr>| {
        part.unwrap_or_default()
            .to_string_lossy()
            .replace(char::is_control, " ")
    };
    Item {
        title: text(file.file_stem()),
        folder: text(file.parent().and_then(Path::file_name)),
        length: None,
        broken: None,
        file,
    }
}

/// Says when a mix goes on, from the settings that are not off.
fn signals(every: Option<String>, gap: Option<String>) -> String {
    let every = every.map(|time| format!("after {time}"));
    let gap = gap.map(|time| format!("on gaps of {time}"));
    let when: Vec<String> = every.into_iter().chain(gap).collect();
    if when.is_empty() {
        "by hand only".into()
    } else {
        when.join(", ")
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::visual::Settings;

    pub fn app(files: &[&str]) -> App {
        App::new(Setup {
            files: files.iter().map(PathBuf::from).collect(),
            title: "Music".into(),
            open: true,
            folder: Vec::new(),
            place: Some(Choice::computer(&Default::default())),
            port: 5901,
            volume: 100,
            shuffle: false,
            repeat: false,
            visualizer: None,
            settings: Settings::default(),
            settings_file: None,
            wall: Default::default(),
            notice: None,
        })
    }

    pub fn press(app: &mut App, keys: &str) -> Action {
        let mut last = Action::None;
        for c in keys.chars() {
            let code = match c {
                '\n' => KeyCode::Enter,
                '\x1b' => KeyCode::Esc,
                c => KeyCode::Char(c),
            };
            last = app.key(KeyEvent::from(code));
        }
        last
    }

    const FILES: [&str; 3] = ["Jazz/Blue.flac", "Jazz/Green.flac", "Rock/Blue Sky.mp3"];

    #[test]
    fn filtering_finds_every_word_and_keeps_the_index_of_the_file() {
        let mut app = app(&FILES);
        press(&mut app, "/blue rock\n");
        assert_eq!(app.shown, [2]);
        assert_eq!(press(&mut app, "\n"), Action::Start { first: 2 });
        press(&mut app, "\x1b");
        assert_eq!((app.shown.len(), app.selected), (3, 2));
        // Letters are text while typing a filter, not commands.
        assert_eq!(press(&mut app, "/q"), Action::None);
        assert_eq!(app.shown, []);
        assert_eq!(press(&mut app, "\n\n"), Action::None);
    }

    #[test]
    fn escape_right_before_another_key_still_counts() {
        let mut app = app(&FILES);
        press(&mut app, "/rock");
        app.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::ALT));
        assert_eq!((app.mode, app.shown.len()), (Mode::Help, 3));
    }

    #[test]
    fn the_selection_stays_inside_the_list() {
        let mut app = app(&FILES);
        press(&mut app, "kk");
        assert_eq!(app.selected, 0);
        press(&mut app, "jjjjj");
        assert_eq!(app.selected, 2);
        let mut empty = super::tests::app(&[]);
        assert_eq!(press(&mut empty, "jG\n"), Action::None);
    }

    #[test]
    fn the_selection_follows_the_music_until_it_is_moved() {
        let mut app = app(&FILES);
        let length = Duration::from_secs(9);
        app.started(0, "a".into(), length);
        app.started(1, "b".into(), length);
        assert_eq!(app.selected, 1);
        press(&mut app, "k");
        app.started(2, "c".into(), length);
        assert_eq!(app.selected, 0);
        assert_eq!(app.items[2].title, "c");
    }

    #[test]
    fn space_starts_and_then_pauses() {
        let mut app = app(&FILES);
        assert_eq!(press(&mut app, " "), Action::Start { first: 0 });
        app.started(0, "a".into(), Duration::from_secs(9));
        assert_eq!(press(&mut app, " "), Action::Send(Input::PauseOrResume));
        app.ended(Some("gone".into()));
        assert_eq!(app.message(), Some("gone"));
        assert_eq!(press(&mut app, " "), Action::Start { first: 0 });
    }

    #[test]
    fn a_broken_file_explains_itself() {
        let mut app = app(&FILES);
        app.broken(0, "no audio".into());
        assert_eq!(press(&mut app, "\n"), Action::None);
        assert_eq!(app.message(), Some("Cannot play Blue: no audio"));
    }

    #[test]
    fn computer_and_speaker_have_their_own_volume_keys() {
        let mut app = app(&FILES);
        assert_eq!(press(&mut app, "+"), Action::ComputerVolume(5));
        assert_eq!(press(&mut app, "-"), Action::ComputerVolume(-5));
        assert_eq!(press(&mut app, ">"), Action::None);
        choose_speaker(&mut app);
        assert_eq!(press(&mut app, ">"), Action::SpeakerVolume(2));
        assert_eq!(press(&mut app, "<"), Action::SpeakerVolume(-2));
        assert_eq!(press(&mut app, "v-"), Action::ComputerVolume(-5));
        // The arrows never change a volume: they move the music on both pages.
        press(&mut app, "v");
        let right = KeyEvent::from(KeyCode::Right);
        let left = KeyEvent::from(KeyCode::Left);
        assert_eq!(app.key(right), Action::Send(Input::Forward(STEP)));
        press(&mut app, "f");
        assert_eq!(app.key(right), Action::Send(Input::Forward(STEP)));
        assert_eq!(app.key(left), Action::Send(Input::Back(STEP)));
    }

    pub fn choose_speaker(app: &mut App) {
        app.found(Choice {
            name: "Gallery".into(),
            detail: "Sonos".into(),
            place: Place::Speaker {
                udn: crate::domain::Udn("R_1".into()),
                coordinator: "127.0.0.1:1400".parse().unwrap(),
                port: 1,
            },
        });
        app.highlighted = app.outputs.len() - 1;
        assert!(matches!(app.choose(), Action::Choose(_)));
    }

    #[test]
    fn a_speaker_gets_the_system_audio_with_our_music_in_it() {
        let mut app = app(&FILES);
        assert_eq!(app.speaker(), None);
        choose_speaker(&mut app);
        assert!(app.speaker().is_some());
        press(&mut app, "f");
        assert_eq!(press(&mut app, " "), Action::PauseSystem);
        app.started(0, "a".into(), Duration::from_secs(9));
        assert!(app.speaker().is_some());
        assert!(app.hears_device() && !app.wants_device());
        assert_eq!(press(&mut app, " "), Action::Send(Input::PauseOrResume));
        app.ended(None);
        assert!(app.speaker().is_some());
        // Opened with a speaker, so the computer's outputs were never listed.
        app.outputs.remove(0);
        app.back_to_computer();
        assert!(app.place().is_none());
        app.computer(&Default::default(), Vec::new());
        assert_eq!(app.speaker(), None);
        assert_eq!(app.place().unwrap().name, "This computer");
    }

    #[test]
    fn the_output_button_opens_a_picker_and_returns_to_its_page() {
        let mut app = app(&FILES);
        press(&mut app, "f");
        for open in ["o", "\n"] {
            assert_eq!(press(&mut app, open), Action::Search);
            assert_eq!(app.mode, Mode::Outputs);
            press(&mut app, "\x1b");
            assert_eq!(app.mode, Mode::Home);
        }
        assert!(matches!(press(&mut app, "o\n"), Action::Choose(_)));
        assert_eq!(app.mode, Mode::Home);
        press(&mut app, "fo\x1b");
        assert_eq!(app.mode, Mode::List);
    }

    #[test]
    fn t_and_z_change_style_and_zoom_and_the_picture_becomes_light() {
        let mut app = app(&FILES);
        press(&mut app, "v");
        assert!(app.show.art().is_none());
        press(&mut app, "t");
        assert_eq!(app.show.settings.show(Knob::Style, 0), "dots");
        assert!(app.show.art().is_some() && app.unsaved);
        press(&mut app, "tt");
        assert!(app.show.art().is_none());
        press(&mut app, "z");
        assert_eq!(app.show.settings.show(Knob::Zoom, 0), "in");
        assert!(app.show.art().is_some());
    }

    #[test]
    fn the_mix_of_wallpapers_can_be_random_and_goes_back_to_the_same_one() {
        use wallpaper::Knob;
        let mut app = app(&FILES);
        press(&mut app, "wm");
        assert!(
            app.wall_mix()
                .is_some_and(|text| text.starts_with("shuffle, after 30 s"))
        );
        press(&mut app, "oo");
        assert_eq!(app.wall.settings.show(Knob::MixOrder), "random");
        let (right, left) = (
            KeyEvent::from(KeyCode::Right),
            KeyEvent::from(KeyCode::Left),
        );
        app.key(right);
        let first = app.wall.settings.parts();
        app.key(right);
        assert_ne!(app.wall.settings.parts(), first);
        app.key(left);
        assert_eq!(app.wall.settings.parts(), first);
        assert!(app.wall.settings.is_on(Knob::Mix));
        app.key(left);
        assert_eq!(app.wall.settings.show(Knob::Look), "neon");
        press(&mut app, "a");
        assert!(!app.wall.settings.is_on(Knob::InNeon));
    }

    #[test]
    fn up_and_down_change_the_speed_of_all_scenes_and_keep_the_scene() {
        let mut app = app(&FILES);
        press(&mut app, "v");
        let scene = app.show.scene();
        app.key(KeyEvent::from(KeyCode::Up));
        press(&mut app, "k");
        assert_eq!(app.show.settings.get(Knob::AllPace, 0), 120);
        app.key(KeyEvent::from(KeyCode::Down));
        assert_eq!(app.show.settings.get(Knob::AllPace, 0), 110);
        assert!(app.show.scene() == scene && app.unsaved);
        assert!(app.message().is_some_and(|text| text.contains("110%")));
    }

    #[test]
    fn the_wallpaper_is_a_section_of_its_own_with_its_own_settings() {
        use wallpaper::Knob;
        let mut app = app(&FILES);
        press(&mut app, "w");
        assert!(app.shows_wallpaper() && !app.shows_visualizer());
        let right = KeyEvent::from(KeyCode::Right);
        app.key(right);
        assert_eq!(app.wall.settings.show(Knob::Look), "mandala");
        press(&mut app, "s");
        assert!(app.mode == Mode::WallSettings && app.shows_wallpaper());
        press(&mut app, "jl");
        assert_eq!(app.wall.settings.show(Knob::Pattern), "hopalong");
        assert_eq!(app.wall.settings.show(Knob::Look), "custom");
        assert!(app.wall_unsaved && !app.unsaved);
        press(&mut app, "r");
        let said = Some("Render mode quality: 60 fps, full detail, full colours");
        assert_eq!(app.message(), said);
        press(&mut app, "R?");
        assert!(app.mode == Mode::Help && app.shows_wallpaper());
        assert_eq!(app.wall.settings, wallpaper::Settings::default());
        press(&mut app, "?\x1b\x1b");
        assert_eq!(app.mode, Mode::List);
        // From one full screen to the other, and back to where it began.
        press(&mut app, "fvw");
        assert!(app.shows_wallpaper());
        press(&mut app, "vsw");
        assert!(app.mode == Mode::Wallpaper);
        press(&mut app, "v");
        assert!(app.shows_visualizer() && !app.shows_wallpaper());
        press(&mut app, "\x1b");
        assert_eq!(app.mode, Mode::Home);
    }

    #[test]
    fn the_folder_opens_only_when_asked_for() {
        let mut app = App::new(Setup {
            files: Vec::new(),
            title: "Music".into(),
            open: false,
            folder: vec!["Music".into()],
            place: Some(Choice::computer(&Default::default())),
            port: 5901,
            volume: 100,
            shuffle: false,
            repeat: false,
            visualizer: None,
            settings: Settings::default(),
            settings_file: None,
            wall: Default::default(),
            notice: None,
        });
        assert_eq!(app.mode, Mode::Home);
        press(&mut app, "v\x1b");
        assert_eq!(app.mode, Mode::Home);
        assert_eq!(press(&mut app, "f"), Action::OpenFolder);
        app.folder_read(vec!["a.flac".into(), "b.flac".into()]);
        assert_eq!((app.mode, app.shown.len()), (Mode::List, 2));
        press(&mut app, "v\x1b");
        assert_eq!(app.mode, Mode::List);
        press(&mut app, "f");
        assert_eq!(app.mode, Mode::Home);
        // It is read once.
        assert_eq!(press(&mut app, "f"), Action::None);
    }

    #[test]
    fn shuffling_begins_with_the_current_track() {
        let mut app = app(&FILES);
        app.started(1, "b".into(), Duration::from_secs(9));
        let Action::Send(Input::Order(order)) = press(&mut app, "s") else {
            panic!("no new order");
        };
        assert_eq!((order.len(), order[0]), (3, 1));
        let sorted = Action::Send(Input::Order(vec![0, 1, 2]));
        assert_eq!(press(&mut app, "s"), sorted);
    }

    #[test]
    fn the_visualizer_follows_the_music_or_else_the_device() {
        let mut app = app(&FILES);
        assert!(app.wants_device());
        press(&mut app, "v");
        assert!(app.shows_visualizer() && app.wants_device());
        app.started(0, "a".into(), Duration::from_secs(9));
        assert!(!app.wants_device());
        press(&mut app, "d");
        assert!(app.wants_device());
        press(&mut app, "d");
        assert!(!app.wants_device());
        app.ended(None);
        assert!(app.wants_device());
        press(&mut app, "v");
        assert!(app.wants_device() && !app.shows_visualizer());
    }

    #[test]
    fn keys_in_the_visualizer() {
        let mut app = app(&FILES);
        app.started(0, "a".into(), Duration::from_secs(9));
        press(&mut app, "v");
        press(&mut app, "l");
        assert_eq!(app.show.scene(), 1);
        press(&mut app, "hh");
        assert_eq!(app.show.scene(), SCENES.len() - 1);
        let palette = app.show.settings.palette();
        press(&mut app, "c");
        assert_ne!(app.show.settings.palette(), palette);
        press(&mut app, "ii");
        assert!(app.shows_caption());
        press(&mut app, "i");
        assert!(!app.shows_caption());
        assert_eq!(press(&mut app, " "), Action::Send(Input::PauseOrResume));
        assert_eq!(press(&mut app, "n"), Action::Send(Input::Next));
        press(&mut app, "?");
        assert!(app.mode == Mode::Help && app.shows_visualizer());
        press(&mut app, "x");
        assert_eq!(app.mode, Mode::Visualizer);
        press(&mut app, "\x1b");
        assert_eq!(app.mode, Mode::List);
        press(&mut app, "v");
        assert_eq!(press(&mut app, "q"), Action::Quit);
    }

    #[test]
    fn reactivity_can_be_set_for_one_scene_and_for_all() {
        let mut app = app(&FILES);
        press(&mut app, "v]]");
        assert_eq!(app.message(), Some("Reactivity of donut: 120%"));
        press(&mut app, "{");
        assert_eq!(app.message(), Some("Reactivity of all scenes: 90%"));
        let settings = &app.show.settings;
        assert_eq!(settings.get(Knob::Scene, 0), 120);
        assert_eq!(settings.get(Knob::Scene, 1), 100);
        assert_eq!(settings.get(Knob::All, 0), 90);
        assert!(app.unsaved);
    }

    #[test]
    fn the_panel_sets_what_is_selected() {
        let mut app = app(&FILES);
        press(&mut app, "vs");
        assert!(app.mode == Mode::Settings && app.shows_visualizer());
        // Down to "Change after", 10 s more, and off with the default again.
        press(&mut app, "jjjjjjjjjjjjjjjjll");
        assert_eq!(app.show.settings.show(Knob::Every, 0), "40 s");
        press(&mut app, "0");
        assert_eq!(app.show.settings.show(Knob::Every, 0), "30 s");
        press(&mut app, "k\n");
        assert_eq!(app.mix().unwrap(), "after 30 s, on gaps of 0.5 s");
        press(&mut app, "kkkkkkkkkkkkkkkk");
        assert_eq!(SPECS[app.knob].knob, Knob::Speed);
        press(&mut app, "H");
        assert_eq!(app.show.settings.get(Knob::Speed, 0), 50);
        press(&mut app, "?x\x1b");
        assert_eq!(app.mode, Mode::Visualizer);
    }

    #[test]
    fn scenes_are_added_to_and_removed_from_the_mix() {
        let mut app = app(&FILES);
        press(&mut app, "vx");
        assert_eq!(app.message(), Some("donut removed from the mix: 16 scenes"));
        press(&mut app, "ejj x");
        assert!(app.mode == Mode::Scenes && app.shows_visualizer());
        assert_eq!(
            app.message(),
            Some("mandelbrot added to the mix: 16 scenes")
        );
        assert!(app.show.settings.is_on(Knob::InMix, 2));
        press(&mut app, "aa");
        assert!((0..SCENES.len()).all(|n| !app.show.settings.is_on(Knob::InMix, n)));
        press(&mut app, "x");
        assert_eq!(app.show.settings.mixed(), [2]);
        press(&mut app, "\n");
        assert_eq!(app.show.scene(), 2);
        press(&mut app, "\x1b");
        assert_eq!(app.mode, Mode::Visualizer);
    }

    #[test]
    fn choosing_an_output_moves_the_music() {
        let mut app = app(&FILES);
        assert_eq!(press(&mut app, "o"), Action::Search);
        let sink = Sink {
            name: "hdmi".into(),
            description: "Television".into(),
            is_default: false,
        };
        for _ in 0..2 {
            app.computer(&Default::default(), vec![sink.clone()]);
        }
        assert_eq!(app.outputs.len(), 2);
        let Action::Choose(choice) = press(&mut app, "j\n") else {
            panic!("nothing was chosen");
        };
        assert_eq!(choice.detail, "hdmi");
        assert_eq!(app.place().map(|c| c.name.as_str()), Some("Television"));
    }
}
