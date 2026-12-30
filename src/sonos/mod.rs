//! Sonos players: who is there, how they are grouped, and transport control.

mod find;
mod soap;
mod topology;
mod transport;
mod volume;

pub use find::{Report, find};
pub use soap::Error;
pub use topology::{Household, Speaker, household};
pub use transport::Transport;
pub use volume::GroupVolume;

/// The port every Sonos player serves its control API on.
pub const CONTROL_PORT: u16 = 1400;
