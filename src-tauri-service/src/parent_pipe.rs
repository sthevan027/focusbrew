//! What the app tells the tracker over stdin, and stopping when the app goes away.
//!
//! The app starts the tracker with a piped stdin and keeps the write end. Two things travel
//! on it:
//! - **end of input** (the app stopped it, or died for any reason) sets the stop flag, so the
//!   open segment is flushed and no process is left behind;
//! - **one line per change** of the Activity Tracking switch: `activity on` / `activity off`.
//!
//! Recording app usage is OFF until the app says `activity on`. A tracker started only for the
//! AI integration therefore never looks at the foreground app.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Command-line flag the app passes. Without it (dev console, manual run) stdin is ignored.
pub const FLAG: &str = "--exit-with-parent";
/// For a manual run from a console: start with recording on (the app never passes this).
pub const RECORD_FLAG: &str = "--record-activity";
pub const ACTIVITY_ON: &str = "activity on";
pub const ACTIVITY_OFF: &str = "activity off";

/// Applies one control line. Anything else is ignored, so a newer app can add lines.
pub fn apply_line(line: &str, record: &AtomicBool) {
    match line.trim() {
        ACTIVITY_ON => record.store(true, Ordering::Relaxed),
        ACTIVITY_OFF => record.store(false, Ordering::Relaxed),
        _ => {}
    }
}

/// Reads `input` line by line until it ends or fails, then sets `stop`.
pub fn wait_for_end(mut input: impl Read, stop: &AtomicBool, record: &AtomicBool) {
    let mut pending: Vec<u8> = Vec::new();
    let mut buf = [0u8; 64];
    while let Ok(n) = input.read(&mut buf) {
        if n == 0 {
            break;
        }
        pending.extend_from_slice(&buf[..n]);
        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            apply_line(&String::from_utf8_lossy(&line), record);
        }
        // A line that never ends must not grow without bound.
        if pending.len() > 1024 {
            pending.clear();
        }
    }
    stop.store(true, Ordering::Relaxed);
}

/// Watches stdin on its own thread.
pub fn watch_stdin(stop: Arc<AtomicBool>, record: Arc<AtomicBool>) {
    std::thread::spawn(move || wait_for_end(std::io::stdin(), &stop, &record));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn run(bytes: &[u8], record_at_start: bool) -> (bool, bool) {
        let stop = AtomicBool::new(false);
        let record = AtomicBool::new(record_at_start);
        wait_for_end(Cursor::new(bytes.to_vec()), &stop, &record);
        (stop.load(Ordering::Relaxed), record.load(Ordering::Relaxed))
    }

    #[test]
    fn the_end_of_input_sets_the_stop_flag() {
        assert!(run(b"ignored bytes", false).0);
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
        wait_for_end(Broken, &stop, &AtomicBool::new(false));
        assert!(stop.load(Ordering::Relaxed));
    }

    #[test]
    fn nothing_is_recorded_unless_the_app_says_so() {
        assert!(!run(b"", false).1);
        assert!(!run(b"hello\nactivity maybe\n", false).1);
    }

    #[test]
    fn on_and_off_lines_change_the_switch_and_the_last_one_wins() {
        assert!(run(b"activity on\n", false).1);
        assert!(!run(b"activity on\nactivity off\n", true).1);
        assert!(run(b"activity off\r\nactivity on\r\n", false).1, "CRLF is fine");
    }

    #[test]
    fn a_line_without_its_newline_is_not_applied() {
        assert!(!run(b"activity on", false).1);
    }
}
