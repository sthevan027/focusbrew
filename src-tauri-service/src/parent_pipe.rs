//! Stops the tracker when the app that started it goes away.
//!
//! The app starts the tracker with a piped stdin and keeps the write end. Closing it, or the
//! app dying for any reason, is seen here as end-of-input and sets the stop flag, so the open
//! segment is flushed and no process is left behind.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Command-line flag the app passes. Without it (dev console, manual run) stdin is ignored.
pub const FLAG: &str = "--exit-with-parent";

/// Reads `input` until it ends or fails, then sets `stop`.
pub fn wait_for_end(mut input: impl Read, stop: &AtomicBool) {
    let mut buf = [0u8; 64];
    while matches!(input.read(&mut buf), Ok(n) if n > 0) {}
    stop.store(true, Ordering::Relaxed);
}

/// Watches stdin on its own thread.
pub fn watch_stdin(stop: Arc<AtomicBool>) {
    std::thread::spawn(move || wait_for_end(std::io::stdin(), &stop));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn the_end_of_input_sets_the_stop_flag() {
        let stop = AtomicBool::new(false);
        wait_for_end(Cursor::new(b"ignored bytes".to_vec()), &stop);
        assert!(stop.load(Ordering::Relaxed));
    }

    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("closed"))
        }
    }

    #[test]
    fn a_broken_pipe_also_stops_the_tracker() {
        let stop = AtomicBool::new(false);
        wait_for_end(Broken, &stop);
        assert!(stop.load(Ordering::Relaxed));
    }
}
