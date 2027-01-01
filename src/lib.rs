pub mod audio;
pub mod capture;
pub mod cast;
pub mod config;
pub mod control;
pub mod detour;
pub mod discovery;
pub mod domain;
pub mod media;
pub mod output;
pub mod player;
#[cfg(unix)]
pub mod pulse;
pub mod sonos;
pub mod stream;
pub mod system_stream;
pub mod test_tone;
pub mod tone_stream;
pub mod tui;
pub mod visual;
pub mod wallpaper;
#[cfg(windows)]
pub mod winaudio;
