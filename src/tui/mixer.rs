//! The volumes of the computer and of the speaker, on a thread of its own:
//! neither may keep the picture waiting.

use std::net::SocketAddrV4;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

use super::News;
use crate::output::{self, Volume};
use crate::sonos::GroupVolume;

/// Others change volumes as well.
const LOOK: Duration = Duration::from_secs(1);

pub enum Turn {
    Computer(i32),
    Speaker(i32),
    /// Whose volumes are meant from now on.
    Use(Used),
}

/// Where the sound goes.
#[derive(Default)]
pub struct Used {
    /// An output by its name, or the default one.
    pub sink: Option<String>,
    pub speaker: Option<SocketAddrV4>,
}

/// Ends when the sender is dropped.
pub fn start(news: Sender<News>) -> Sender<Turn> {
    let (sender, turns) = channel();
    thread::spawn(move || {
        let (mut speaker, mut sink) = (None, None);
        let mut last = None;
        loop {
            let (mut computer_by, mut speaker_by) = (0, 0);
            let mut first = match turns.recv_timeout(LOOK) {
                Ok(turn) => Some(turn),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // A key that is held down must not leave a queue behind.
            while let Some(turn) = first.take().or_else(|| turns.try_recv().ok()) {
                match turn {
                    Turn::Computer(by) => computer_by += by,
                    Turn::Speaker(by) => speaker_by += by,
                    Turn::Use(used) => {
                        speaker = used.speaker.map(GroupVolume::new);
                        sink = used.sink;
                        (computer_by, speaker_by) = (0, 0);
                        // Even if the numbers are the same as before.
                        last = None;
                    }
                }
            }
            let computer = if speaker.is_some() && !output::VOLUME_REACHES_SPEAKERS {
                Err("the computer's does not count on a speaker here. Use < and >.".into())
            } else {
                output::service()
                    .and_then(|service| {
                        output::change_volume(&service, sink.as_deref(), computer_by)
                    })
                    .map_err(|error| error.to_string())
            };
            let group = speaker.map(|speaker| {
                match speaker_by {
                    0 => speaker.get(),
                    by => speaker.change(by),
                }
                .map_err(|error| error.to_string())
            });
            // Only what the user asked for needs an answer when it fails.
            for (asked, error) in [
                (computer_by, computer.as_ref().err()),
                (
                    speaker_by,
                    group.as_ref().and_then(|group| group.as_ref().err()),
                ),
            ] {
                if asked != 0
                    && let Some(error) = error
                {
                    let _ = news.send(News::Message(format!("Volume: {error}")));
                }
            }
            let now: (Option<Volume>, Option<u8>) = (computer.ok(), group.and_then(Result::ok));
            if last != Some(now) {
                last = Some(now);
                let (computer, speaker) = now;
                if news.send(News::Volumes { computer, speaker }).is_err() {
                    return;
                }
            }
        }
    });
    sender
}
