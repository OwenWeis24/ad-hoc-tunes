//! Settings kept between runs, and the delay that a running `stream-system` tells
//! the visualizer.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use crate::visual::Settings;
use crate::wallpaper;

/// `%APPDATA%\ad-hoc-tunes\visualizer.conf`. `None` without that folder.
#[cfg(windows)]
pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    let base = base.filter(|path| path.is_absolute())?;
    Some(base.join("ad-hoc-tunes").join("visualizer.conf"))
}

/// `$XDG_CONFIG_HOME/ad-hoc-tunes/visualizer.conf`, usually below `~/.config`.
/// `None` without a home folder.
#[cfg(not(windows))]
pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        // Anything else is to be ignored, says the specification.
        .filter(|path| path.is_absolute())
        .or_else(|| Some(std::env::home_dir()?.join(".config")))?;
    Some(base.join("ad-hoc-tunes").join("visualizer.conf"))
}

/// The file of the wallpaper, beside that of the visualizer.
pub fn wallpaper_path() -> Option<PathBuf> {
    Some(path()?.with_file_name("wallpaper.conf"))
}

/// The settings and the lines that made no sense. Without a file, the usual ones.
pub fn load(path: &Path) -> io::Result<(Settings, Vec<String>)> {
    read(path, Settings::from_text)
}

pub fn load_wallpaper(path: &Path) -> io::Result<(wallpaper::Settings, Vec<String>)> {
    read(path, wallpaper::Settings::from_text)
}

/// Where speakers were last time, beside the settings.
pub struct KnownSpeakers(Option<PathBuf>);

/// More than any home has.
const MOST_SPEAKERS: usize = 32;

impl KnownSpeakers {
    pub fn new() -> Self {
        Self(path().map(|path| path.with_file_name("speakers")))
    }

    /// None at all if that cannot be read: a search finds them as well.
    pub fn get<Address: FromStr>(&self) -> Vec<Address> {
        let text = self.0.as_ref().map(std::fs::read_to_string);
        let text = text.and_then(Result::ok).unwrap_or_default();
        let addresses = text.lines().filter_map(|line| line.trim().parse().ok());
        addresses.take(MOST_SPEAKERS).collect()
    }

    /// Keeps the old ones if none were found, for example away from home.
    pub fn remember(&self, found: &[impl ToString]) {
        let mut found: Vec<String> = found.iter().map(ToString::to_string).collect();
        found.sort();
        found.dedup();
        if found.is_empty() || found == self.get::<String>() {
            return;
        }
        if let Some(path) = &self.0 {
            let text: String = found.iter().map(|address| address.clone() + "\n").collect();
            // Only the next search is slower without it.
            let _ = save(path, &text);
        }
    }
}

impl Default for KnownSpeakers {
    fn default() -> Self {
        Self::new()
    }
}

fn read<T: Default>(path: &Path, parse: fn(&str) -> T) -> io::Result<T> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(parse(&text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Default::default()),
        Err(error) => Err(error),
    }
}

/// Replaces the file as a whole, so that a crash cannot leave half of one.
pub fn save(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let new = path.with_extension(format!("new-{}", std::process::id()));
    std::fs::write(&new, text)?;
    std::fs::rename(&new, path)
}

/// How far a speaker is behind this computer, for other processes of the user.
pub struct SpeakerDelay {
    path: PathBuf,
    /// Windows lets others see that a file is open, and so that we still run.
    #[cfg(windows)]
    open: std::sync::Mutex<Option<std::fs::File>>,
}

/// The folder for the user's running programs.
fn running_folder() -> Option<PathBuf> {
    if cfg!(windows) {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        Some(base.join("ad-hoc-tunes"))
    } else if cfg!(target_os = "macos") {
        // Every user has their own.
        Some(std::env::temp_dir())
    } else {
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
    }
}

impl SpeakerDelay {
    /// `None` without a folder for the user's running programs.
    pub fn new() -> Option<Self> {
        let folder = running_folder()?;
        folder.is_absolute().then(|| Self::within(&folder))
    }

    fn within(folder: &Path) -> Self {
        Self {
            path: folder.join("ad-hoc-tunes-speaker-delay"),
            #[cfg(windows)]
            open: std::sync::Mutex::default(),
        }
    }

    #[cfg(windows)]
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<std::fs::File>> {
        self.open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[cfg(windows)]
    pub fn tell(&self, delay: Duration) -> io::Result<()> {
        use std::io::{Seek, Write};

        // Of one length, so that nothing of the last one is left.
        let text = format!("{:10} {:10}\n", std::process::id(), delay.as_millis());
        let mut open = self.lock();
        let file = match open.as_mut() {
            Some(file) => file,
            None => {
                if let Some(folder) = self.path.parent() {
                    std::fs::create_dir_all(folder)?;
                }
                open.insert(std::fs::File::create(&self.path)?)
            }
        };
        file.rewind()?;
        file.write_all(text.as_bytes())
    }

    #[cfg(not(windows))]
    pub fn tell(&self, delay: Duration) -> io::Result<()> {
        let text = format!("{} {}\n", std::process::id(), delay.as_millis());
        let new = self.path.with_extension(std::process::id().to_string());
        std::fs::write(&new, text)?;
        std::fs::rename(&new, &self.path)
    }

    pub fn withdraw(&self) {
        // Not that of another process.
        if self
            .read()
            .is_some_and(|(process, _)| process == std::process::id())
        {
            let _ = std::fs::remove_file(&self.path);
        }
        #[cfg(windows)]
        drop(self.lock().take());
    }

    /// `None` if nothing streams, also if a program ended without cleaning up.
    pub fn current(&self) -> Option<Duration> {
        let (process, delay) = self.read()?;
        self.is_alive(process).then_some(delay)
    }

    #[cfg(not(windows))]
    fn is_alive(&self, process: u32) -> bool {
        use rustix::process::{Pid, test_kill_process};

        let process = i32::try_from(process).ok().and_then(Pid::from_raw);
        process.is_some_and(|process| test_kill_process(process).is_ok())
    }

    /// Nobody can have a file to themselves that another program holds open.
    #[cfg(windows)]
    fn is_alive(&self, _: u32) -> bool {
        use std::os::windows::fs::OpenOptionsExt;

        let alone = std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(&self.path);
        alone.is_err_and(|error| error.kind() != ErrorKind::NotFound)
    }

    fn read(&self) -> Option<(u32, Duration)> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        let (process, delay) = text.trim().split_once(' ')?;
        let delay = Duration::from_millis(delay.trim().parse().ok()?);
        Some((process.parse().ok()?, delay))
    }
}

/// Withdraws the delay when streaming ends in any way.
pub struct Telling(pub SpeakerDelay);

impl Drop for Telling {
    fn drop(&mut self) {
        self.0.withdraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_speakers_are_kept_until_others_are_found() {
        let folder = std::env::temp_dir().join(format!("tunes-known-{}", std::process::id()));
        let known = KnownSpeakers(Some(folder.join("speakers")));
        assert!(known.get::<String>().is_empty());
        known.remember(&["192.0.2.2:1400", "192.0.2.1:1400", "192.0.2.2:1400"]);
        known.remember(&[] as &[String]);
        assert_eq!(known.get::<String>(), ["192.0.2.1:1400", "192.0.2.2:1400"]);
        std::fs::remove_dir_all(&folder).unwrap();
    }
    use crate::visual::Knob;

    #[test]
    fn what_was_saved_is_loaded() {
        let folder = std::env::temp_dir().join(format!("tunes-config-{}", std::process::id()));
        let path = folder.join("deeper").join("visualizer.conf");
        assert_eq!(load(&path).unwrap().0, Settings::default());
        let mut settings = Settings::default();
        for steps in [3, -5] {
            settings.adjust(Knob::All, 0, steps, false);
            save(&path, &settings.to_text()).unwrap();
            assert_eq!(load(&path).unwrap(), (settings.clone(), Vec::new()));
        }
        assert_eq!(std::fs::read_dir(folder.join("deeper")).unwrap().count(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_delay_counts_only_while_its_program_runs() {
        let folder = std::env::temp_dir().join(format!("tunes-delay-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let delay = SpeakerDelay::within(&folder);
        assert_eq!(delay.current(), None);
        {
            let telling = Telling(SpeakerDelay::within(&folder));
            telling.0.tell(Duration::from_millis(1340)).unwrap();
            assert_eq!(delay.current(), Some(Duration::from_millis(1340)));
        }
        assert_eq!(delay.current(), None);
        // Of a process that cannot exist.
        std::fs::write(&delay.path, "4294967295 900\n").unwrap();
        assert_eq!(delay.current(), None);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
