use focusbrew_tracker::api::AppState;
use focusbrew_tracker::collector::{self, ErrorGate};
use focusbrew_tracker::models::Config;
use focusbrew_tracker::storage::Storage;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn run_returns_promptly_when_stop_is_already_set() {
    let state = AppState::new(Storage::open_memory().unwrap(), Config::default());
    let stop = Arc::new(AtomicBool::new(true));

    tokio::time::timeout(Duration::from_secs(2), collector::run(state, stop, Arc::new(AtomicBool::new(true))))
        .await
        .expect("collector should stop without waiting for a tick");
}

/// The real detector against the real desktop: this is the check that was missing when the
/// collector ran in Session 0 and recorded nothing while every other test stayed green.
/// Needs an interactive session with a foreground window, so it only runs on request:
///   cargo test --test test_collector -- --ignored
#[tokio::test]
#[ignore = "needs an interactive desktop session with a foreground window"]
async fn real_collection_writes_rows_for_the_foreground_app() {
    let state = AppState::new(Storage::open_memory().unwrap(), Config::default());
    let stop = Arc::new(AtomicBool::new(false));
    let stopper = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        stopper.store(true, Ordering::Relaxed);
    });

    collector::run(state.clone(), stop, Arc::new(AtomicBool::new(true))).await;

    let rows: i64 = state
        .storage
        .lock()
        .await
        .db
        .query_row("SELECT COUNT(*) FROM activities", [], |r| r.get(0))
        .unwrap();
    assert!(rows > 0, "no rows after 3 s: the detector sees no foreground window in this session");
}

#[test]
fn error_gate_reports_a_new_failure_once_then_stays_quiet() {
    let mut gate = ErrorGate::default();
    assert!(gate.report(Err("No foreground window found")).is_some());
    assert!(gate.report(Err("No foreground window found")).is_none());
    assert!(gate.report(Err("Process 4 not found")).is_some(), "a different error is news");
}

#[test]
fn error_gate_reports_recovery_once() {
    let mut gate = ErrorGate::default();
    gate.report(Err("No foreground window found"));
    assert!(gate.report(Ok(())).is_some());
    assert!(gate.report(Ok(())).is_none());
}

#[test]
fn error_gate_is_silent_while_healthy() {
    assert!(ErrorGate::default().report(Ok(())).is_none());
}

fn fake_app(_: u32) -> Result<focusbrew_tracker::detector::ActiveApp, String> {
    Ok(focusbrew_tracker::detector::ActiveApp { app_name: "Code.exe".into(), is_idle: false, timestamp: 0 })
}

async fn rows(state: &AppState) -> i64 {
    state.storage.lock().await.db.query_row("SELECT COUNT(*) FROM activities", [], |r| r.get(0)).unwrap()
}

/// Runs the collector for `secs` seconds; `flip_at` sets the switch to a value after a delay.
async fn collect(state: &AppState, record: &Arc<AtomicBool>, calls: &Arc<std::sync::atomic::AtomicUsize>, secs: f64, flip_at: Option<(f64, bool)>) {
    let stop = Arc::new(AtomicBool::new(false));
    let stopper = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs_f64(secs)).await;
        stopper.store(true, Ordering::Relaxed);
    });
    if let Some((at, value)) = flip_at {
        let record = record.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs_f64(at)).await;
            record.store(value, Ordering::Relaxed);
        });
    }
    let calls = calls.clone();
    collector::run_with(state.clone(), stop, record.clone(), move |_| {
        calls.fetch_add(1, Ordering::Relaxed);
        fake_app(0)
    })
    .await;
}

#[tokio::test]
async fn with_recording_off_the_detector_is_never_called_and_nothing_is_written() {
    let state = AppState::new(Storage::open_memory().unwrap(), Config::default());
    let record = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    collect(&state, &record, &calls, 2.5, None).await;
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(rows(&state).await, 0);
}

#[tokio::test]
async fn turning_recording_on_starts_writing_and_turning_it_off_stops() {
    let state = AppState::new(Storage::open_memory().unwrap(), Config::default());
    let record = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    // Off at first, on after 0.5 s, run long enough to see a few samples.
    collect(&state, &record, &calls, 3.5, Some((0.5, true))).await;
    assert!(calls.load(Ordering::Relaxed) >= 2, "the detector runs while recording is on");
    assert!(rows(&state).await >= 1, "the open segment is flushed when the collector ends");

    // Now off for good: no further detector calls and no new rows.
    let before_rows = rows(&state).await;
    record.store(false, Ordering::Relaxed);
    let before_calls = calls.load(Ordering::Relaxed);
    collect(&state, &record, &calls, 2.5, None).await;
    assert_eq!(calls.load(Ordering::Relaxed), before_calls);
    assert_eq!(rows(&state).await, before_rows);
}

#[tokio::test]
async fn switching_off_while_running_closes_the_open_segment() {
    let state = AppState::new(Storage::open_memory().unwrap(), Config::default());
    let record = Arc::new(AtomicBool::new(true));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    // On, then off at 2 s; the collector keeps running until 4.5 s.
    collect(&state, &record, &calls, 4.5, Some((2.0, false))).await;
    let seen = calls.load(Ordering::Relaxed);
    assert!((1..=4).contains(&seen), "the detector stopped being called after the switch, saw {seen}");
    assert_eq!(rows(&state).await, 1, "the segment closed at the switch, not at the end of the run");
}
