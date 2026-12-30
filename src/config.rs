//! Settings kept between runs, and the delay that a running `stream-system` tells
//! the visualizer.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::visual::Settings;
use crate::wallpaper;

/// `$XDG_CONFIG_HOME/ad-hoc-tunes/visualizer.conf`, usually below `~/.config`.
/// `None` without a home folder.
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
pub struct SpeakerDelay(PathBuf);

impl SpeakerDelay {
    /// `None` without a folder for the user's running programs.
    pub fn new() -> Option<Self> {
        let folder = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)?;
        folder.is_absolute().then(|| Self::within(&folder))
    }

    fn within(folder: &Path) -> Self {
        Self(folder.join("ad-hoc-tunes-speaker-delay"))
    }

    pub fn tell(&self, delay: Duration) -> io::Result<()> {
        let text = format!("{} {}\n", std::process::id(), delay.as_millis());
        let new = self.0.with_extension(std::process::id().to_string());
        std::fs::write(&new, text)?;
        std::fs::rename(&new, &self.0)
    }

    pub fn withdraw(&self) {
        // Not that of another process.
        if self
            .read()
            .is_some_and(|(process, _)| process == std::process::id())
        {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// `None` if nothing streams, also if a program ended without cleaning up.
    pub fn current(&self) -> Option<Duration> {
        let (process, delay) = self.read()?;
        let alive = Path::new("/proc").join(process.to_string()).exists();
        alive.then_some(delay)
    }

    fn read(&self) -> Option<(u32, Duration)> {
        let text = std::fs::read_to_string(&self.0).ok()?;
        let (process, delay) = text.trim().split_once(' ')?;
        let delay = Duration::from_millis(delay.parse().ok()?);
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
        std::fs::write(&delay.0, "4294967295 900\n").unwrap();
        assert_eq!(delay.current(), None);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
