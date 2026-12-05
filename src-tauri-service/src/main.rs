// Release builds have no console window: the tracker is started at logon by the HKCU Run entry
// (see install-autostart.ps1) and must stay invisible. Dev builds keep the console.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use focusbrew_tracker::{app, collector, log, restart_policy};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::process::{Command, ExitStatus};
use std::thread;
use std::time::Duration;

fn main() {
    // Check if running as worker (relaunched by supervisor) or as supervisor
    let is_worker = std::env::args().any(|arg| arg == "--worker");

    if is_worker {
        run_worker();
    } else {
        run_supervisor();
    }
}

fn run_worker() {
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

        // Ctrl+C in a dev console still flushes the open segment before exiting.
        let stop = Arc::new(AtomicBool::new(false));
        let on_ctrl_c = stop.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                on_ctrl_c.store(true, Ordering::Relaxed);
            }
        });

        collector::run(state, stop).await;
    });
}

fn run_supervisor() {
    let exe_path = std::env::current_exe().unwrap_or_else(|_| "focusbrew-tracker.exe".into());
    let mut tracker = restart_policy::RestartTracker::new(restart_policy::RestartPolicy::default());

    loop {
        // Start worker as subprocess
        let result = Command::new(&exe_path)
            .arg("--worker")
            .spawn()
            .and_then(|mut child| child.wait());

        match result {
            Ok(status) => {
                let exit_code = status.code().unwrap_or(-1);

                // Clean exit (code 0) or Ctrl+C: restart without waiting
                if exit_code == 0 || is_ctrl_c_exit(&status) {
                    log::write("worker exited cleanly, restarting");
                    tracker.record_clean_exit();
                    continue;
                }

                // Error exit: apply backoff policy
                log::write(&format!("worker crashed with code {}, applying restart policy", exit_code));
                match tracker.record_restart(true) {
                    Ok(Some(wait_duration)) => {
                        log::write(&format!(
                            "waiting {:?} before restart attempt",
                            wait_duration
                        ));
                        thread::sleep(wait_duration);
                    }
                    Ok(None) => {
                        // Should not happen with current logic
                        continue;
                    }
                    Err(reason) => {
                        log::write(&format!("giving up: {}", reason));
                        std::process::exit(1);
                    }
                }
            }
            Err(e) => {
                log::write(&format!("failed to spawn worker: {}", e));
                match tracker.record_restart(true) {
                    Ok(Some(wait_duration)) => {
                        thread::sleep(wait_duration);
                    }
                    Ok(None) => {
                        continue;
                    }
                    Err(reason) => {
                        log::write(&format!("giving up: {}", reason));
                        std::process::exit(1);
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn is_ctrl_c_exit(status: &ExitStatus) -> bool {
    // Windows uses STATUS_CONTROL_C_EXIT (0xC000013A) which maps to exit code 3221225786 or similar
    // For Ctrl+C handling in Windows, check for specific signals
    // However, tokio's Ctrl+C handler in the worker should exit with code 0
    false
}

#[cfg(not(target_os = "windows"))]
fn is_ctrl_c_exit(status: &ExitStatus) -> bool {
    // On Unix, Ctrl+C sends SIGINT (signal 2)
    use std::os::unix::process::ExitStatusExt;
    status.signal() == Some(2)
}
