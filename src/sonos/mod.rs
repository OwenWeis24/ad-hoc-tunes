//! Sonos players: who is there, how they are grouped, and transport control.

mod find;
mod soap;
mod topology;
mod transport;

pub use find::{Unreachable, find};
pub use soap::Error;
pub use topology::{Household, Speaker, household};
pub use transport::Transport;

/// The port every Sonos player serves its control API on.
pub const CONTROL_PORT: u16 = 1400;
