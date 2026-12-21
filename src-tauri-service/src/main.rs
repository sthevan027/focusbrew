// Release builds have no console window. The app starts this process from its own install
// folder and stops it again; nothing here registers itself to start at logon. Dev builds keep
// the console.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use focusbrew_tracker::{app, collector, log, parent_pipe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn main() {
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(e) => {
            log::write(&format!("cannot start runtime: {e}"));
            std::process::exit(1);
        }
    };

    runtime.block_on(async {
        let state = match app::open_state() {
            Ok(state) => state,
            Err(e) => {
                log::write(&e);
                std::process::exit(1);
            }
        };
        // Also how a second instance is refused: the port is already bound.
        if let Err(e) = app::start_http(state.clone()).await {
            log::write(&e);
            std::process::exit(1);
        }

        // Ctrl+C in a dev console, or the app closing our stdin, flushes the open segment
        // before exiting.
        let stop = Arc::new(AtomicBool::new(false));
        // Recording app usage starts OFF. Only the app (a line on stdin) or a developer
        // passing --record-activity turns it on.
        let record = Arc::new(AtomicBool::new(std::env::args().any(|arg| arg == parent_pipe::RECORD_FLAG)));
        if std::env::args().any(|arg| arg == parent_pipe::FLAG) {
            parent_pipe::watch_stdin(stop.clone(), record.clone());
        }
        let on_ctrl_c = stop.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                on_ctrl_c.store(true, Ordering::Relaxed);
            }
        });

        collector::run(state, stop, record).await;
    });
}
