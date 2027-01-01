//! How the holder outlives its terminal and is told to quit, on Linux and macOS.

use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::thread;

use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};

/// Ctrl-C and a closed terminal are not meant for the holder.
pub fn detach(holder: &mut std::process::Command) {
    holder.process_group(0);
}

/// Some terminals and desktops end every process they have started, and not only the
/// one in front. The holder must still clean up.
pub fn when_told_to_quit(quit: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let (mut told, waker) = UnixStream::pair()?;
    for signal in [SIGTERM, SIGHUP, SIGINT, SIGQUIT] {
        signal_hook::low_level::pipe::register(signal, waker.try_clone()?)?;
    }
    thread::spawn(move || {
        let _ = told.read(&mut [0]);
        quit();
    });
    Ok(())
}
