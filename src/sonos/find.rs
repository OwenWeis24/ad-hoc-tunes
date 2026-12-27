use std::collections::HashSet;
use std::net::SocketAddrV4;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

use super::{Error, Household, Speaker, household};
use crate::discovery::{Attempt, Search};

/// Limits how many requests a flood of forged replies can cause.
const MAX_DEVICES: usize = 64;

/// What a search did, apart from the speakers it reported.
#[derive(Debug, Default)]
pub struct Report {
    pub attempts: Vec<Attempt>,
    /// Devices that answered the search but not their control port.
    pub unreachable: Vec<(SocketAddrV4, Error)>,
}

/// Searches the network and reports each visible speaker once, as soon as it is
/// known, until the search window closes or `on_speaker` breaks. A slow device
/// does not delay the others.
pub fn find(
    search: &Search,
    mut on_speaker: impl FnMut(&Speaker, &Household) -> ControlFlow<()>,
) -> Report {
    let stop = &AtomicBool::new(false);
    let (address_sender, addresses) = mpsc::channel();
    let (answer_sender, answers) = mpsc::channel();

    thread::scope(|scope| {
        let searching = scope.spawn(move || search.run(stop, &address_sender));
        scope.spawn(move || {
            let mut asked = HashSet::new();
            for address in addresses {
                if asked.len() < MAX_DEVICES && asked.insert(address) {
                    let answer = answer_sender.clone();
                    scope.spawn(move || answer.send((address, household(address))));
                }
            }
        });

        let mut reported = HashSet::new();
        let mut unreachable = Vec::new();
        'answers: for (address, answer) in answers {
            match answer {
                Ok(home) => {
                    for speaker in home.speakers() {
                        if reported.insert(speaker.udn.clone())
                            && on_speaker(speaker, &home).is_break()
                        {
                            stop.store(true, Ordering::Relaxed);
                            break 'answers;
                        }
                    }
                }
                Err(error) => unreachable.push((address, error)),
            }
        }
        Report {
            attempts: searching.join().unwrap_or_default(),
            unreachable,
        }
    })
}
