//! Local music files: finding them, reading their tags and decoding them.

mod files;
mod source;
mod track;

use std::fmt;

pub use files::collect;
pub use track::{Reader, Track};

/// Why a file cannot be played, or cannot be played further.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub(crate) fn new(reason: impl fmt::Display) -> Self {
        Self(reason.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}
