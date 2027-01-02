//! The full-screen interface. `app` holds the state and turns keys into actions,
//! `view` draws it, and this file connects both to the player and the terminal.

mod app;
mod background;
mod mixer;
mod screen;
mod view;

use std::io;
use std::num::NonZeroUsize;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyEventKind};

use crate::audio::{Frame, FrameReader, Spectrum};
use crate::capture::Capture;
use crate::cast::Timing;
use crate::config::{self, SpeakerDelay};
use crate::detour::Detour;
use crate::discovery::Search;
use crate::domain::SampleRate;
use crate::media::{Track, collect};
use crate::output;
use crate::player::{Input, Notice, Place, Player, shuffled};
use crate::sonos::find;
use crate::system_stream::{self, stream_system};
use crate::visual::{Ear, Settings};
use crate::wallpaper;

pub use app::Choice;
use app::{Action, App, Mode, System};
use mixer::{Turn, Used};

/// About 30 pictures per second.
const FRAME_TIME: Duration = Duration::from_millis(33);
/// The lists hardly change while nothing sounds. A key is still answered at once.
const SILENT_TIME: Duration = Duration::from_millis(100);
/// Titles and lengths are read ahead for this many files at most, because that
/// opens each one.
const READ_AHEAD: usize = 500;

/// The usual rate of PipeWire, Windows and macOS.
const DEVICE_RATE: u32 = 48_000;
/// Room for what the computer plays while a picture is drawn.
const DEVICE_ROOM: NonZeroUsize = NonZeroUsize::new(24_000).expect("non-zero");
/// Without news for this long, the computer is silent.
const DEVICE_SILENT: Duration = Duration::from_millis(200);
/// The longest delay of the device audio, and how often a new one is looked for.
const DEVICE_MEMORY: Duration = Duration::from_secs(12);
const DELAY_LOOK: Duration = Duration::from_secs(1);
/// The picture takes on a new delay by running this part of the time faster or
/// slower, so that nothing jumps. A larger difference is not worth the wait.
const GLIDE: f64 = 0.1;
const GLIDE_MOST: Duration = Duration::from_millis(500);
/// What the speaker has in hand when the network hesitates.
const SPEAKER_BUFFER: Duration = Duration::from_millis(500);
const DEVICE_RETRY: Duration = Duration::from_secs(5);

/// What to show at the start.
pub struct Setup {
    pub files: Vec<PathBuf>,
    /// Named above the list, for example the folder that was opened.
    pub title: String,
    /// Show the files at once. Otherwise `folder` is read when the user wants it.
    pub open: bool,
    pub folder: Vec<PathBuf>,
    pub place: Option<Choice>,
    /// Serves audio to speakers.
    pub port: u16,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: bool,
    /// Begin with this scene of `visual::SCENES` instead of the list.
    pub visualizer: Option<usize>,
    pub settings: Settings,
    /// Where changed settings are saved.
    pub settings_file: Option<PathBuf>,
    pub wall: Wall,
    /// Said at the start.
    pub notice: Option<String>,
}

/// The wallpaper: whether to begin with it, and how it looks.
#[derive(Default)]
pub struct Wall {
    pub open: bool,
    pub settings: wallpaper::Settings,
    pub file: Option<PathBuf>,
}

/// News from the other threads.
enum News {
    Started {
        index: usize,
        track: Track,
    },
    Position {
        position: Duration,
        paused: bool,
        sound: Vec<Frame>,
        rate: SampleRate,
    },
    Known {
        index: usize,
        label: String,
        length: Duration,
    },
    Broken {
        index: usize,
        reason: String,
    },
    Message(String),
    Folder(Vec<PathBuf>),
    Volumes {
        computer: Option<output::Volume>,
        speaker: Option<u8>,
    },
    /// From the stream with this number.
    System(u32, system_stream::Notice),
    SystemEnded(u32, String),
    Ended(Option<String>),
    Found(Choice),
    SearchDone,
}

struct Session {
    input: Sender<Input>,
    thread: JoinHandle<()>,
}

/// The computer's sound on its way to a speaker.
struct Stream {
    number: u32,
    place: Place,
    input: Sender<system_stream::Input>,
    /// It is not wanted any more, perhaps before it has begun.
    over: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// Shows the interface until the user leaves it.
pub fn run(setup: Setup) -> io::Result<()> {
    let (sender, news) = channel();
    let port = setup.port;
    let settings_file = setup.settings_file.clone();
    let wall_file = setup.wall.file.clone();
    let folder = setup.folder.clone();
    let mut app = App::new(setup);
    read_ahead(&app, &sender);
    let mut terminal = screen::open()?;
    app.terminal = background::look();
    if !view::is_exact() {
        // A colour that is only similar would not match.
        app.terminal.color = None;
    }
    let mut ui = Ui {
        session: None,
        stream: None,
        leaving: None,
        detour: None,
        sink: None,
        streams: 0,
        stream_delay: None,
        mixer: mixer::start(sender.clone()),
        folder,
        complaint: String::new(),
        sender,
        port,
        settings_file,
        wall_file,
        ear: Ear::new(),
        music: (Vec::new(), SampleRate::CD),
        told_delay: SpeakerDelay::new(),
        measured: None,
        delay: None,
        looked: None,
        device: None,
        retry_device: None,
        last: Instant::now(),
    };
    if app.page == Mode::Home {
        ui.search(&mut app);
    }
    if let Some(choice) = app.place().cloned() {
        ui.act(&mut app, Action::Choose(choice));
    }
    let result = ui.run(&mut app, &news, &mut terminal);
    screen::close();
    // After the terminal is back, because a speaker may take a moment to stop.
    ui.stop();
    ui.stop_stream(&mut app);
    if let Some(leaving) = ui.leaving.take() {
        let _ = leaving.join();
    }
    // It would look for a new output when ours is gone.
    ui.device = None;
    ui.detour = None;
    result.and(ui.save(&mut app))
}

fn start_detour() -> Result<Detour, Box<dyn std::error::Error>> {
    Ok(Detour::start(&std::env::current_exe()?)?)
}

struct Ui {
    session: Option<Session>,
    stream: Option<Stream>,
    /// The stream before, while its speaker stops. The next one waits for it,
    /// and the picture for neither.
    leaving: Option<JoinHandle<()>>,
    /// What every program plays into. `None` if that is not possible.
    detour: Option<Detour>,
    /// The output of this computer that is heard now, if the detour leads to one.
    sink: Option<String>,
    /// How many streams there have been.
    streams: u32,
    stream_delay: Option<Duration>,
    mixer: Sender<Turn>,
    folder: Vec<PathBuf>,
    /// Why the system audio cannot be shown, as last said.
    complaint: String,
    sender: Sender<News>,
    port: u16,
    settings_file: Option<PathBuf>,
    wall_file: Option<PathBuf>,
    ear: Ear,
    /// What the player's output is making heard now.
    music: (Vec<Frame>, SampleRate),
    told_delay: Option<SpeakerDelay>,
    /// How far a speaker that gets the device audio is behind.
    measured: Option<Duration>,
    /// The same as the picture has it, which follows smoothly.
    delay: Option<Duration>,
    looked: Option<Instant>,
    device: Option<Device>,
    retry_device: Option<Instant>,
    last: Instant,
}

/// Waits for a key or a new size of the window.
#[cfg(unix)]
fn is_event_before(until: Instant) -> io::Result<bool> {
    event::poll(until.saturating_duration_since(Instant::now()))
}

/// Waiting for the console of Windows ends only at the steps of its clock, 15.6 ms
/// apart, which leaves 39 of 60 pictures per second. `sleep` is exact.
#[cfg(windows)]
fn is_event_before(until: Instant) -> io::Result<bool> {
    const STEP: Duration = Duration::from_millis(5);
    loop {
        if event::poll(Duration::ZERO)? {
            return Ok(true);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        thread::sleep(left.min(STEP));
    }
}

/// Everything that this computer plays, from every program.
struct Device {
    capture: Capture,
    reader: FrameReader,
    latest: Vec<Frame>,
    heard_at: Instant,
}

fn count_frames(time: Duration) -> usize {
    (time.as_secs_f64() * f64::from(DEVICE_RATE)) as usize
}

/// The delay for the next picture, `dt` after the one that had `shown`.
fn glide(shown: Option<Duration>, goal: Option<Duration>, dt: Duration) -> Option<Duration> {
    let (Some(shown), Some(goal)) = (shown, goal) else {
        return goal;
    };
    if shown.abs_diff(goal) > GLIDE_MOST {
        return Some(goal);
    }
    let step = dt.mul_f64(GLIDE);
    Some(goal.clamp(shown.saturating_sub(step), shown + step))
}

impl Device {
    fn open() -> Result<Self, output::Error> {
        let rate = SampleRate::new(DEVICE_RATE).unwrap_or(SampleRate::CD);
        let (capture, reader) = Capture::start(&output::service()?, rate, DEVICE_ROOM)?;
        Ok(Self {
            capture,
            reader,
            latest: Vec::new(),
            heard_at: Instant::now(),
        })
    }

    /// The samples of a while ago. Empty when there were none.
    fn hear(&mut self, delay: Duration) -> &[Frame] {
        let mut block = [Frame::SILENCE; 1024];
        loop {
            let count = self.reader.read(&mut block);
            if count == 0 {
                break;
            }
            let quiet = self.heard_at.elapsed();
            if quiet > DEVICE_SILENT {
                // What comes later must not move up to what was before.
                let gap = count_frames(quiet.min(DEVICE_MEMORY));
                self.latest.resize(self.latest.len() + gap, Frame::SILENCE);
            }
            self.latest.extend(&block[..count]);
            self.heard_at = Instant::now();
        }
        // Not for every picture: this moves all the others.
        let most = count_frames(DEVICE_MEMORY);
        if self.latest.len() > 2 * most {
            self.latest.drain(..self.latest.len() - most);
        }
        let quiet = self.heard_at.elapsed();
        if quiet > delay + DEVICE_SILENT {
            return &[];
        }
        let back = count_frames(delay.saturating_sub(quiet));
        let end = self.latest.len().saturating_sub(back);
        &self.latest[end.saturating_sub(Spectrum::FRAMES)..end]
    }
}

impl Ui {
    fn run(
        &mut self,
        app: &mut App,
        news: &Receiver<News>,
        terminal: &mut screen::Terminal,
    ) -> io::Result<()> {
        loop {
            self.send(Input::Status);
            for item in news.try_iter() {
                self.learn(app, item);
            }
            self.reconcile(app);
            app.tick();
            let started = Instant::now();
            let dt = started - std::mem::replace(&mut self.last, started);
            self.listen(app, dt);
            let size = terminal.size()?;
            let (width, height) = (size.width.into(), size.height.into());
            (app.show.terminal, app.wall.terminal) = (app.backdrop(), app.backdrop());
            if app.shows_visualizer() {
                app.show.advance(dt, &self.ear.sound, width, height);
            } else if app.shows_wallpaper() {
                app.wall.advance(dt, &self.ear.sound, width, height);
            }
            terminal.draw(|frame| view::draw(app, frame))?;

            // Every key that is waiting is handled before the next picture.
            let time = if app.shows_visualizer() {
                app.show.settings.frame_time()
            } else if app.shows_wallpaper() {
                app.wall.settings.frame_time()
            } else if app.silent {
                SILENT_TIME
            } else {
                FRAME_TIME
            };
            let mut until = started + time;
            while is_event_before(until)? {
                until = started;
                if let Event::Key(key) = event::read()?
                    && key.kind != KeyEventKind::Release
                {
                    let action = app.key(key);
                    if action == Action::Quit {
                        return Ok(());
                    }
                    // Not for every step of a slider.
                    if !matches!(app.mode, Mode::Settings | Mode::WallSettings)
                        && let Err(error) = self.save(app)
                    {
                        app.say(format!("Cannot save the settings: {error}"));
                    }
                    self.act(app, action);
                }
            }
        }
    }

    fn save(&self, app: &mut App) -> io::Result<()> {
        // Tried once per change: a full disk must not be asked again and again.
        if std::mem::take(&mut app.unsaved)
            && let Some(file) = &self.settings_file
        {
            config::save(file, &app.show.settings.to_text())?;
        }
        if std::mem::take(&mut app.wall_unsaved)
            && let Some(file) = &self.wall_file
        {
            config::save(file, &app.wall.settings.to_text())?;
        }
        Ok(())
    }

    /// Hears either the music or everything the computer plays.
    fn listen(&mut self, app: &mut App, dt: Duration) {
        if !app.hears_device() {
            self.device = None;
            self.retry_device = None;
            app.listening = None;
        } else if self.device.is_none() && self.retry_device.is_none_or(|at| Instant::now() > at) {
            match Device::open() {
                Ok(device) => {
                    self.device = Some(device);
                    self.complaint.clear();
                }
                Err(error) => {
                    // This goes on in the background; once is enough.
                    let complaint = error.to_string();
                    if self.complaint != complaint {
                        self.complaint.clone_from(&complaint);
                        app.say(complaint);
                    }
                    self.retry_device = Some(Instant::now() + DEVICE_RETRY);
                }
            }
        }
        if let Some(device) = &self.device {
            if let Some(error) = device.capture.failure() {
                app.say(error.to_string());
                app.listening = None;
                self.device = None;
                self.retry_device = Some(Instant::now() + DEVICE_RETRY);
            } else {
                app.listening = Some(match (&self.sink, app.place()) {
                    // Everything is recorded from our own output, which says nothing.
                    (Some(_), Some(choice)) => choice.name.clone(),
                    _ => device.capture.output(),
                });
            }
        }
        let rate = SampleRate::new(DEVICE_RATE).unwrap_or(SampleRate::CD);
        if app.hears_device() && self.looked.is_none_or(|at| at.elapsed() > DELAY_LOOK) {
            self.looked = Some(Instant::now());
            self.measured = self.told_delay.as_ref().and_then(SpeakerDelay::current);
        }
        if self.stream.is_some() {
            self.measured = self.stream_delay;
        }
        self.delay = glide(self.delay, self.measured, dt);
        app.device_delay = self.delay;
        let settings = &app.show.settings;
        let (frames, rate) = match &mut self.device {
            Some(device) => {
                let delay = settings.corrected(self.delay.unwrap_or_default());
                (device.hear(delay), rate)
            }
            None if app.hears_device() => (&[][..], rate),
            None => (&self.music.0[..], self.music.1),
        };
        self.ear.hear(frames, rate, dt.as_secs_f32().min(0.1));
        app.levels(&self.ear.exact);
        app.silent = frames.iter().all(|frame| *frame == Frame::SILENCE);
    }

    fn learn(&mut self, app: &mut App, news: News) {
        match news {
            News::Started { index, track } => {
                app.started(index, track.label().to_owned(), track.duration());
            }
            News::Known {
                index,
                label,
                length,
            } => app.known(index, label, length),
            News::Position {
                position,
                paused,
                sound,
                rate,
            } => {
                self.music = (sound, rate);
                app.position(position, paused);
            }
            News::Broken { index, reason } => app.broken(index, reason),
            News::Message(text) => app.say(text),
            News::Folder(files) => {
                app.folder_read(files);
                read_ahead(app, &self.sender);
            }
            News::Volumes { computer, speaker } => {
                if computer.is_none() && self.sink.is_some() {
                    // Unplugged. The sound goes to another output.
                    app.back_to_computer();
                    self.route(app);
                    app.say("That output is gone. The sound goes to another one.".into());
                }
                app.computer_volume = computer;
                app.speaker_volume = speaker;
            }
            News::System(number, notice) => {
                if self
                    .stream
                    .as_ref()
                    .is_some_and(|stream| stream.number == number)
                {
                    self.learn_system(app, notice);
                }
            }
            News::SystemEnded(number, reason) => {
                if self
                    .stream
                    .as_ref()
                    .is_some_and(|stream| stream.number == number)
                {
                    self.stop_stream(app);
                    app.back_to_computer();
                    if app.place().is_none() {
                        self.search(app);
                    }
                    self.route(app);
                    app.say(format!("The sound is back on this computer: {reason}"));
                }
            }
            News::Ended(error) => {
                if let Some(session) = self.session.take() {
                    let _ = session.thread.join();
                }
                self.music.0.clear();
                app.ended(error);
            }
            News::Found(choice) => app.found(choice),
            News::SearchDone => app.searching = false,
        }
    }

    fn act(&mut self, app: &mut App, action: Action) {
        match action {
            Action::None | Action::Quit => {}
            Action::Send(input) => self.send(input),
            Action::Start { first } => {
                // A pause of the speaker was meant for what played before.
                if app.system == Some(System::Paused) {
                    self.act(app, Action::PauseSystem);
                }
                app.device = false;
                if self.session.is_some() {
                    self.send(Input::Play(first));
                } else {
                    self.start(app, first);
                }
            }
            Action::Search => self.search(app),
            Action::Choose(_) => {
                self.reconcile(app);
                self.route(app);
            }
            Action::PauseSystem => {
                if let Some(stream) = &self.stream {
                    let _ = stream.input.send(system_stream::Input::PauseOrResume);
                }
            }
            Action::OpenFolder => {
                let (folder, sender) = (self.folder.clone(), self.sender.clone());
                thread::spawn(move || {
                    let (files, failures) = collect(&folder);
                    let _ = sender.send(News::Folder(files));
                    if let Some((path, error)) = failures.first() {
                        let text = format!("Cannot read {}: {error}", path.display());
                        let _ = sender.send(News::Message(text));
                    }
                });
            }
            Action::ComputerVolume(by) => drop(self.mixer.send(Turn::Computer(by))),
            Action::SpeakerVolume(by) => drop(self.mixer.send(Turn::Speaker(by))),
        }
    }

    /// Leads the detour to the chosen output of this computer. A speaker gets the
    /// sound from its stream instead. The volumes follow.
    fn route(&mut self, app: &mut App) {
        let mut used = Used::default();
        self.sink = None;
        match app.place().map(|choice| &choice.place) {
            Some(Place::Speaker { coordinator, .. }) => used.speaker = Some(*coordinator),
            Some(Place::Computer { sink, .. }) => {
                let passed = match self.detour.take().map_or_else(start_detour, Ok) {
                    Ok(mut detour) => detour
                        .pass_to(sink.as_deref())
                        // If not, its end gives the computer its own output back.
                        .map(|name| (detour, name))
                        .map_err(|error| error.to_string()),
                    Err(error) => Err(error.to_string()),
                };
                match passed {
                    Ok((detour, name)) => {
                        self.detour = Some(detour);
                        used.sink = Some(name.clone());
                        self.sink = Some(name);
                    }
                    Err(error) => app.say(error),
                }
            }
            None => {}
        }
        let _ = self.mixer.send(Turn::Use(used));
    }

    /// Lets the computer's sound go where the user wants it, with our own music
    /// in it like that of any other program.
    fn reconcile(&mut self, app: &mut App) {
        let wanted = app.speaker().cloned();
        if self.stream.as_ref().map(|stream| &stream.place) == wanted.as_ref() {
            return;
        }
        self.stop_stream(app);
        if let Some(place) = wanted {
            self.start_stream(app, place);
        }
    }

    fn start_stream(&mut self, app: &mut App, place: Place) {
        let Place::Speaker {
            coordinator, port, ..
        } = place
        else {
            return;
        };
        let kept = match self.detour.take().map_or_else(start_detour, Ok) {
            Ok(mut detour) => {
                let kept = detour.keep();
                self.detour = Some(detour);
                kept.map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        };
        self.streams += 1;
        let number = self.streams;
        let (input, inputs) = channel();
        let sender = self.sender.clone();
        let target = system_stream::Target {
            coordinator,
            port,
            rate: SampleRate::new(DEVICE_RATE).unwrap_or(SampleRate::CD),
            buffer: SPEAKER_BUFFER,
            timing: Timing::default(),
        };
        let before = self.leaving.take();
        let over = Arc::new(AtomicBool::new(false));
        let is_over = Arc::clone(&over);
        let thread = thread::spawn(move || {
            // It may have the same speaker, and has the same port.
            if let Some(before) = before {
                let _ = before.join();
            }
            if is_over.load(Ordering::Acquire) {
                return;
            }
            let stream = || -> Result<(), Box<dyn std::error::Error>> {
                // Without the detour both would be heard, one after the other.
                kept?;
                let service = output::service()?;
                stream_system(&service, target, &inputs, |notice| {
                    let _ = sender.send(News::System(number, notice));
                })?;
                Ok(())
            };
            let reason = stream().err().map(|error| error.to_string());
            let _ = sender.send(News::SystemEnded(number, reason.unwrap_or_default()));
        });
        app.system = Some(System::Connecting);
        self.stream = Some(Stream {
            number,
            place,
            input,
            over,
            thread,
        });
    }

    /// The speaker is told in the background: one that does not answer would keep
    /// the picture waiting for seconds.
    fn stop_stream(&mut self, app: &mut App) {
        if let Some(stream) = self.stream.take() {
            stream.over.store(true, Ordering::Release);
            let _ = stream.input.send(system_stream::Input::Quit);
            self.leaving = Some(stream.thread);
        }
        self.stream_delay = None;
        app.system = None;
    }

    fn learn_system(&mut self, app: &mut App, notice: system_stream::Notice) {
        use system_stream::Notice;
        match notice {
            Notice::Playing => app.system = Some(System::Playing),
            Notice::Delay(delay) => self.stream_delay = Some(delay),
            Notice::Paused => app.system = Some(System::Paused),
            Notice::Stopped(failure) => {
                app.system = Some(System::Paused);
                app.say(format!(
                    "The speaker stopped: {failure}. Space starts it again."
                ));
            }
            Notice::Output(_) | Notice::Status(_) => {}
        }
    }

    fn send(&self, input: Input) {
        if let Some(session) = &self.session {
            // A player that has just ended says so itself.
            let _ = session.input.send(input);
        }
    }

    /// The music always plays on the default output, which takes it to a speaker
    /// if one is chosen, and moves it along when the user chooses another.
    fn start(&mut self, app: &mut App, first: usize) {
        let place = match output::service() {
            Ok(service) => Place::Computer {
                service,
                sink: None,
            },
            Err(error) => return app.say(error.to_string()),
        };
        let plan = app.plan(first);
        let (input, inputs) = channel();
        let sender = self.sender.clone();
        let mut rate = SampleRate::CD;
        let notify = {
            let sender = sender.clone();
            move |notice: Notice<'_>| {
                let news = match notice {
                    Notice::Track { number, track } => {
                        rate = track.rate();
                        News::Started {
                            index: number - 1,
                            track: track.clone(),
                        }
                    }
                    Notice::Status {
                        position,
                        paused,
                        sound,
                        ..
                    } => News::Position {
                        position,
                        paused,
                        sound: sound.to_vec(),
                        rate,
                    },
                    Notice::Unplayable { number, reason, .. } => News::Broken {
                        index: number - 1,
                        reason: reason.to_string(),
                    },
                    Notice::Damaged(pieces) => News::Message(format!(
                        "The file is damaged: {pieces} pieces were replaced by silence."
                    )),
                    Notice::CutShort(reason) => {
                        News::Message(format!("The track was cut short: {reason}."))
                    }
                    Notice::NoVolume => {
                        News::Message("Set a speaker's volume on the speaker or in its app.".into())
                    }
                    Notice::Playing(_) | Notice::Paused(_) => return,
                };
                let _ = sender.send(news);
            }
        };
        let player = match Player::new(plan, place, Timing::default(), notify) {
            Ok(player) => player,
            Err(error) => return app.say(error.to_string()),
        };
        let thread = thread::spawn(move || {
            let error = player.run(&inputs).err().map(|error| error.to_string());
            let _ = sender.send(News::Ended(error));
        });
        self.session = Some(Session { input, thread });
    }

    /// Lists this computer's outputs at once, and speakers as they answer.
    fn search(&self, app: &mut App) {
        match output::service().and_then(|service| {
            let sinks = output::sinks(&service)?;
            Ok((service, sinks))
        }) {
            Ok((service, sinks)) => app.computer(&service, sinks),
            Err(error) => app.say(error.to_string()),
        }
        if app.searching {
            return;
        }
        app.searching = true;
        let (sender, port) = (self.sender.clone(), self.port);
        thread::spawn(move || {
            match Search::everywhere(port) {
                Ok(search) => {
                    let known = config::KnownSpeakers::new();
                    let mut addresses = Vec::new();
                    find(&search, &known.get(), |speaker, home| {
                        addresses.push(speaker.address);
                        if let Some(choice) = Choice::speaker(speaker, home, port) {
                            let _ = sender.send(News::Found(choice));
                        }
                        ControlFlow::Continue(())
                    });
                    known.remember(&addresses);
                }
                Err(error) => {
                    let _ = sender.send(News::Message(format!("Cannot search: {error}")));
                }
            }
            let _ = sender.send(News::SearchDone);
        });
    }

    fn stop(&mut self) {
        if let Some(session) = self.session.take() {
            let _ = session.input.send(Input::Quit);
            let _ = session.thread.join();
        }
    }
}

/// Reads titles and lengths while the interface is already in use.
fn read_ahead(app: &App, sender: &Sender<News>) {
    let files: Vec<PathBuf> = app.files().take(READ_AHEAD).cloned().collect();
    let sender = sender.clone();
    thread::spawn(move || {
        for (index, file) in files.iter().enumerate() {
            let news = match Track::open(file) {
                Ok(track) => News::Known {
                    index,
                    label: track.label().to_owned(),
                    length: track.duration(),
                },
                Err(reason) => News::Broken {
                    index,
                    reason: reason.to_string(),
                },
            };
            // The interface was closed.
            if sender.send(news).is_err() {
                return;
            }
        }
    });
}

/// The order in which files play, beginning with one of them.
fn order(count: usize, shuffle: bool, first: usize) -> (Vec<usize>, usize) {
    if shuffle {
        (shuffled(count, Some(first)), 0)
    } else {
        ((0..count).collect(), first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_delay_is_taken_on_smoothly_unless_it_is_far_away() {
        const PICTURE: Duration = Duration::from_millis(33);
        let ms = |ms| Some(Duration::from_millis(ms));
        assert_eq!(glide(None, ms(1800), PICTURE), ms(1800));
        assert_eq!(glide(ms(1800), None, PICTURE), None);
        assert_eq!(glide(ms(1800), ms(2400), PICTURE), ms(2400));
        for goal in [1700, 1900] {
            let (mut shown, mut pictures) = (ms(1800), 0);
            while shown != ms(goal) {
                let next = glide(shown, ms(goal), PICTURE);
                assert!(next.unwrap().abs_diff(shown.unwrap()) <= PICTURE / 10);
                (shown, pictures) = (next, pictures + 1);
            }
            // A second for 100 ms.
            assert!((30..=32).contains(&pictures), "{pictures}");
        }
    }
}
