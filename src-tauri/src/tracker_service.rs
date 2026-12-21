//! Runs `focusbrew-tracker.exe` (the Activity Tracking / AI state service) for the app.
//!
//! The tracker ships in the install folder, next to `focusbrew.exe`. The app starts it while
//! something needs it (an AI target is connected, or Activity Tracking is on) and stops it when
//! neither is true or when the app closes. The tracker only looks at (and records) the foreground
//! app while Activity Tracking is on: the app tells it so with one line on its stdin
//! (`activity on` / `activity off`), right after each start and on every change. Without that
//! line the tracker records nothing. It never copies itself anywhere, never writes a Run
//! key and never relaunches itself: if it dies, this module restarts it, a few times and with
//! growing waits, then gives up and the screen shows the service as stopped.

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::commands::ACTIVITY_PORT;
use crate::Shared;

pub const EXE_NAME: &str = "focusbrew-tracker.exe";
/// Makes the tracker exit when its stdin closes, i.e. when we stop it or the app dies.
const PARENT_FLAG: &str = "--exit-with-parent";
const ACTIVITY_ON: &str = "activity on";
const ACTIVITY_OFF: &str = "activity off";
/// Waits before restart attempt 1, 2, 3... (the last one repeats).
const BACKOFF: [Duration; 4] =
    [Duration::from_secs(1), Duration::from_secs(5), Duration::from_secs(30), Duration::from_secs(120)];
/// More unexpected exits than this inside `WINDOW` and we stop trying.
const MAX_RESTARTS: usize = 5;
const WINDOW: Duration = Duration::from_secs(5 * 60);
/// How long a stopping tracker gets to flush its open segment before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Nothing needs the tracker.
    Idle,
    Running,
    /// Died; a new start is scheduled.
    Waiting { restarts: usize },
    /// Another process already answers on the port (a dev build, or an older manual install).
    /// It is left alone.
    External,
    /// Too many exits in a row (or the exe is missing). Turning the feature off and on retries.
    GaveUp(String),
}

/// A running tracker process.
pub trait Process {
    /// `Some(code)` once it has exited.
    fn exited(&mut self) -> Option<i32>;
    /// Tells it whether to record app usage. Failures are ignored: a dead process shows up in
    /// `exited` and gets the choice again when it is restarted.
    fn set_activity(&mut self, on: bool);
    /// Asks it to flush and quit; kills it if it does not.
    fn stop(&mut self);
}

pub trait Launcher {
    type Proc: Process;
    fn launch(&self) -> Result<Self::Proc, String>;
    /// Something other than our child already listens on the service port.
    fn port_taken(&self) -> bool;
}

pub struct Keeper<L: Launcher> {
    launcher: L,
    child: Option<L::Proc>,
    /// What the running child was last told about recording (`None` = nothing yet).
    told: Option<bool>,
    /// Set when the app is closing: nothing may be started after that.
    closing: bool,
    /// When each unexpected exit happened.
    exits: Vec<Instant>,
    retry_at: Option<Instant>,
    gave_up: Option<String>,
}

impl<L: Launcher> Keeper<L> {
    pub fn new(launcher: L) -> Self {
        Self { launcher, child: None, told: None, closing: false, exits: Vec::new(), retry_at: None, gave_up: None }
    }

    /// Called about once a second with whether the tracker is needed and whether Activity
    /// Tracking (recording app usage) is on.
    pub fn tick(&mut self, wanted: bool, activity: bool, now: Instant) -> Status {
        if self.closing {
            return Status::Idle;
        }
        if !wanted {
            self.stop_child();
            self.exits.clear();
            self.retry_at = None;
            self.gave_up = None;
            return Status::Idle;
        }
        if let Some(reason) = &self.gave_up {
            return Status::GaveUp(reason.clone());
        }
        if let Some(child) = &mut self.child {
            match child.exited() {
                None => {
                    if self.told != Some(activity) {
                        child.set_activity(activity);
                        self.told = Some(activity);
                    }
                    return Status::Running;
                }
                Some(code) => {
                    self.child = None;
                    self.told = None;
                    self.exits.push(now);
                    self.exits.retain(|t| now.duration_since(*t) < WINDOW);
                    tracing::warn!("focusbrew-tracker saiu com o código {code}");
                    if self.exits.len() > MAX_RESTARTS {
                        return self.give_up(format!(
                            "o serviço parou {} vezes em {} minutos",
                            self.exits.len(),
                            WINDOW.as_secs() / 60
                        ));
                    }
                    let wait = BACKOFF[(self.exits.len() - 1).min(BACKOFF.len() - 1)];
                    self.retry_at = Some(now + wait);
                }
            }
        }
        if let Some(at) = self.retry_at {
            if now < at {
                return Status::Waiting { restarts: self.exits.len() };
            }
        }
        if self.launcher.port_taken() {
            return Status::External;
        }
        match self.launcher.launch() {
            Ok(mut child) => {
                // Tell it the current choice before anything else: it records nothing until told.
                child.set_activity(activity);
                self.told = Some(activity);
                self.child = Some(child);
                self.retry_at = None;
                Status::Running
            }
            Err(e) => self.give_up(e),
        }
    }

    fn give_up(&mut self, reason: String) -> Status {
        tracing::error!("focusbrew-tracker: desisti de reiniciar ({reason})");
        self.gave_up = Some(reason.clone());
        Status::GaveUp(reason)
    }

    /// The app is closing: stops the child and never starts another.
    pub fn shutdown(&mut self) {
        self.closing = true;
        self.stop_child();
    }

    fn stop_child(&mut self) {
        self.told = None;
        if let Some(mut child) = self.child.take() {
            child.stop();
        }
    }
}

// ---- The real process ----

pub struct TrackerProcess {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Process for TrackerProcess {
    fn exited(&mut self) -> Option<i32> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
            Ok(None) => None,
            Err(_) => Some(-1),
        }
    }

    fn set_activity(&mut self, on: bool) {
        if let Some(stdin) = self.stdin.as_mut() {
            let line = if on { ACTIVITY_ON } else { ACTIVITY_OFF };
            let _ = writeln!(stdin, "{line}").and_then(|_| stdin.flush());
        }
    }

    fn stop(&mut self) {
        // Closing stdin is the polite request: the tracker flushes the open segment and exits.
        drop(self.stdin.take());
        let deadline = Instant::now() + STOP_GRACE;
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct RealLauncher {
    exe: Option<PathBuf>,
    port: u16,
}

impl RealLauncher {
    pub fn new(port: u16) -> Self {
        Self { exe: install_exe(), port }
    }
}

/// `focusbrew-tracker.exe` in the folder of the running app.
fn install_exe() -> Option<PathBuf> {
    let app = std::env::current_exe().ok()?;
    Some(app.parent()?.join(EXE_NAME))
}

impl Launcher for RealLauncher {
    type Proc = TrackerProcess;

    fn launch(&self) -> Result<TrackerProcess, String> {
        let exe = self.exe.as_deref().ok_or("não achei a pasta do aplicativo")?;
        spawn(exe).map(|mut child| {
            let stdin = child.stdin.take();
            TrackerProcess { child, stdin }
        })
    }

    fn port_taken(&self) -> bool {
        port_answers(self.port)
    }
}

fn spawn(exe: &Path) -> Result<Child, String> {
    if !exe.is_file() {
        return Err(format!("{EXE_NAME} não está na pasta do aplicativo"));
    }
    let mut command = Command::new(exe);
    command.arg(PARENT_FLAG).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    // Start in the install folder, not in whatever folder the app happened to be launched from.
    if let Some(dir) = exe.parent() {
        command.current_dir(dir);
    }
    // The write end stays open in `TrackerProcess`: closing it (or our own death) is the
    // tracker's stop signal.
    command.spawn().map_err(|e| format!("não consegui iniciar o serviço ({e})"))
}

fn port_answers(port: u16) -> bool {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok()
}

// ---- Wiring into the app ----

pub struct TrackerShared(Mutex<Keeper<RealLauncher>>);

impl TrackerShared {
    pub fn new() -> Self {
        Self(Mutex::new(Keeper::new(RealLauncher::new(ACTIVITY_PORT))))
    }

    /// Used when the app exits.
    pub fn shutdown(&self) {
        if let Ok(mut keeper) = self.0.lock() {
            keeper.shutdown();
        }
    }
}

impl Default for TrackerShared {
    fn default() -> Self {
        Self::new()
    }
}

/// The tracker is needed while an AI target is connected or Activity Tracking is on.
pub fn wanted(ai_connected: bool, activity_tracking_enabled: bool) -> bool {
    ai_connected || activity_tracking_enabled
}

/// The tracker may look at and record apps only when Activity Tracking is on. Being connected to
/// an AI target alone is never a reason to record.
pub fn recording_wanted(activity_tracking_enabled: bool) -> bool {
    activity_tracking_enabled
}

pub fn spawn_supervisor(app: AppHandle) {
    std::thread::Builder::new()
        .name("tracker-service".into())
        .spawn(move || {
            let mut last: Option<Status> = None;
            loop {
                let activity = app.state::<Shared>().lock().config.activity_tracking_enabled;
                let want = wanted(crate::ai_integration::is_connected(), activity);
                let status = {
                    let shared = app.state::<TrackerShared>();
                    let mut keeper = shared.0.lock().unwrap_or_else(|e| e.into_inner());
                    keeper.tick(want, recording_wanted(activity), Instant::now())
                };
                if last.as_ref() != Some(&status) {
                    tracing::info!("focusbrew-tracker: {status:?}");
                    last = Some(status);
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })
        .expect("tracker-service thread");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct World {
        launches: usize,
        stops: usize,
        /// Every `activity on/off` sent, as (launch number starting at 1, value).
        told: Vec<(usize, bool)>,
        /// Every launched process, in order, with its exit code once it "dies".
        deaths: Vec<Rc<RefCell<Option<i32>>>>,
        port_taken: bool,
        launch_error: Option<String>,
    }

    struct FakeProc {
        number: usize,
        death: Rc<RefCell<Option<i32>>>,
        world: Rc<RefCell<World>>,
    }

    impl Process for FakeProc {
        fn exited(&mut self) -> Option<i32> {
            *self.death.borrow()
        }
        fn set_activity(&mut self, on: bool) {
            self.world.borrow_mut().told.push((self.number, on));
        }
        fn stop(&mut self) {
            self.world.borrow_mut().stops += 1;
        }
    }

    struct FakeLauncher(Rc<RefCell<World>>);

    impl Launcher for FakeLauncher {
        type Proc = FakeProc;
        fn launch(&self) -> Result<FakeProc, String> {
            let mut world = self.0.borrow_mut();
            if let Some(e) = &world.launch_error {
                return Err(e.clone());
            }
            world.launches += 1;
            let death = Rc::new(RefCell::new(None));
            world.deaths.push(death.clone());
            let number = world.launches;
            Ok(FakeProc { number, death, world: self.0.clone() })
        }
        fn port_taken(&self) -> bool {
            self.0.borrow().port_taken
        }
    }

    fn setup() -> (Keeper<FakeLauncher>, Rc<RefCell<World>>, Instant) {
        let world = Rc::new(RefCell::new(World::default()));
        (Keeper::new(FakeLauncher(world.clone())), world, Instant::now())
    }

    fn crash_last(world: &Rc<RefCell<World>>) {
        *world.borrow().deaths.last().unwrap().borrow_mut() = Some(1);
    }

    #[test]
    fn it_starts_when_something_needs_it() {
        let (mut m, world, t0) = setup();
        assert_eq!(m.tick(true, false, t0), Status::Running);
        assert_eq!(world.borrow().launches, 1);
        // Still needed and still alive: no second process.
        assert_eq!(m.tick(true, false, t0 + Duration::from_secs(1)), Status::Running);
        assert_eq!(world.borrow().launches, 1);
    }

    #[test]
    fn nothing_starts_while_nothing_needs_it() {
        let (mut m, world, t0) = setup();
        assert_eq!(m.tick(false, false, t0), Status::Idle);
        assert_eq!(world.borrow().launches, 0);
    }

    #[test]
    fn it_stops_when_nothing_needs_it_any_more() {
        let (mut m, world, t0) = setup();
        m.tick(true, false, t0);
        assert_eq!(m.tick(false, false, t0 + Duration::from_secs(1)), Status::Idle);
        assert_eq!(world.borrow().stops, 1);
        // And a repeated "not needed" does not stop anything twice.
        m.tick(false, false, t0 + Duration::from_secs(2));
        assert_eq!(world.borrow().stops, 1);
    }

    #[test]
    fn closing_the_app_stops_it() {
        let (mut m, world, t0) = setup();
        m.tick(true, false, t0);
        m.shutdown();
        assert_eq!(world.borrow().stops, 1);
    }

    #[test]
    fn a_crash_is_restarted_after_the_first_wait() {
        let (mut m, world, t0) = setup();
        m.tick(true, false, t0);
        crash_last(&world);
        let t1 = t0 + Duration::from_secs(10);
        assert_eq!(m.tick(true, false, t1), Status::Waiting { restarts: 1 });
        // 1 second of backoff has not passed yet.
        assert_eq!(m.tick(true, false, t1 + Duration::from_millis(500)), Status::Waiting { restarts: 1 });
        assert_eq!(world.borrow().launches, 1);
        assert_eq!(m.tick(true, false, t1 + Duration::from_secs(1)), Status::Running);
        assert_eq!(world.borrow().launches, 2);
    }

    #[test]
    fn the_wait_grows_with_each_crash() {
        let (mut m, world, mut now) = setup();
        m.tick(true, false, now);
        for wait in [1u64, 5, 30, 120] {
            crash_last(&world);
            assert!(matches!(m.tick(true, false, now), Status::Waiting { .. }));
            // One second short of the wait: still waiting. At the wait: running again.
            assert!(matches!(m.tick(true, false, now + Duration::from_secs(wait) - Duration::from_millis(1)), Status::Waiting { .. }));
            now += Duration::from_secs(wait);
            assert_eq!(m.tick(true, false, now), Status::Running);
        }
    }

    #[test]
    fn it_gives_up_after_too_many_crashes_and_never_loops_forever() {
        let (mut m, world, mut now) = setup();
        m.tick(true, false, now);
        let mut last = Status::Running;
        // Each cycle waits out the backoff so a crash never lands outside the limit by accident.
        for _ in 0..20 {
            crash_last(&world);
            last = m.tick(true, false, now);
            if matches!(last, Status::GaveUp(_)) {
                break;
            }
            now += Duration::from_secs(1);
            while matches!(m.tick(true, false, now), Status::Waiting { .. }) {
                now += Duration::from_secs(1);
            }
        }
        assert!(matches!(last, Status::GaveUp(_)), "gave up, got {last:?}");
        let launches = world.borrow().launches;
        assert_eq!(launches, MAX_RESTARTS + 1, "first start plus {MAX_RESTARTS} restarts");
        // Staying given up: no more launches however long we wait.
        for secs in 1..=600 {
            assert!(matches!(m.tick(true, false, now + Duration::from_secs(secs)), Status::GaveUp(_)));
        }
        assert_eq!(world.borrow().launches, launches);
    }

    #[test]
    fn turning_it_off_and_on_clears_the_give_up() {
        let (mut m, world, now) = setup();
        world.borrow_mut().launch_error = Some("sem exe".into());
        assert!(matches!(m.tick(true, false, now), Status::GaveUp(_)));
        assert_eq!(m.tick(false, false, now), Status::Idle);
        world.borrow_mut().launch_error = None;
        assert_eq!(m.tick(true, false, now + Duration::from_secs(1)), Status::Running);
    }

    #[test]
    fn a_missing_exe_gives_up_at_once_instead_of_retrying() {
        let (mut m, world, t0) = setup();
        world.borrow_mut().launch_error = Some("o serviço não está na pasta".into());
        assert_eq!(m.tick(true, false, t0), Status::GaveUp("o serviço não está na pasta".into()));
        assert_eq!(m.tick(true, false, t0 + Duration::from_secs(60)), Status::GaveUp("o serviço não está na pasta".into()));
    }

    #[test]
    fn crashes_spread_over_a_long_time_do_not_add_up() {
        let (mut m, world, mut now) = setup();
        m.tick(true, false, now);
        for _ in 0..(MAX_RESTARTS * 3) {
            crash_last(&world);
            assert!(matches!(m.tick(true, false, now), Status::Waiting { .. }));
            // Well past the window and the backoff before the next one.
            now += WINDOW + Duration::from_secs(1);
            assert_eq!(m.tick(true, false, now), Status::Running);
        }
    }

    #[test]
    fn another_process_on_the_port_is_left_alone() {
        let (mut m, world, t0) = setup();
        world.borrow_mut().port_taken = true;
        assert_eq!(m.tick(true, false, t0), Status::External);
        assert_eq!(world.borrow().launches, 0);
        m.tick(false, false, t0);
        assert_eq!(world.borrow().stops, 0, "never stops what it did not start");
    }

    #[test]
    fn wanted_means_ai_or_activity_tracking() {
        assert!(!wanted(false, false));
        assert!(wanted(true, false));
        assert!(wanted(false, true));
        assert!(wanted(true, true));
    }

    #[test]
    fn only_ai_connected_tells_it_not_to_record() {
        let (mut m, world, t0) = setup();
        // Needed (AI connected) but Activity Tracking off.
        m.tick(true, false, t0);
        m.tick(true, false, t0 + Duration::from_secs(1));
        assert_eq!(world.borrow().told, vec![(1, false)]);
    }

    #[test]
    fn activity_tracking_on_tells_it_to_record() {
        let (mut m, world, t0) = setup();
        m.tick(true, true, t0);
        assert_eq!(world.borrow().told, vec![(1, true)]);
    }

    #[test]
    fn changing_the_switch_while_running_is_passed_on_once() {
        let (mut m, world, t0) = setup();
        m.tick(true, false, t0);
        m.tick(true, true, t0 + Duration::from_secs(1));
        m.tick(true, true, t0 + Duration::from_secs(2));
        m.tick(true, false, t0 + Duration::from_secs(3));
        assert_eq!(world.borrow().launches, 1, "no restart for a switch change");
        assert_eq!(world.borrow().told, vec![(1, false), (1, true), (1, false)]);
    }

    #[test]
    fn a_restarted_tracker_gets_the_current_choice_again() {
        let (mut m, world, t0) = setup();
        m.tick(true, true, t0);
        crash_last(&world);
        let t1 = t0 + Duration::from_secs(10);
        m.tick(true, true, t1);
        assert_eq!(m.tick(true, true, t1 + Duration::from_secs(1)), Status::Running);
        assert_eq!(world.borrow().told, vec![(1, true), (2, true)]);
    }

    #[test]
    fn after_shutdown_it_is_never_started_again() {
        let (mut m, world, t0) = setup();
        m.tick(true, true, t0);
        m.shutdown();
        assert_eq!(world.borrow().stops, 1);
        // The next ticks still say "wanted", as they would right after the app began to exit.
        assert_eq!(m.tick(true, true, t0 + Duration::from_secs(1)), Status::Idle);
        assert_eq!(m.tick(true, true, t0 + Duration::from_secs(60)), Status::Idle);
        assert_eq!(world.borrow().launches, 1);
    }

    #[test]
    fn recording_is_wanted_only_with_activity_tracking() {
        assert!(!recording_wanted(false));
        assert!(recording_wanted(true));
    }

    #[test]
    fn a_missing_exe_is_reported_by_spawn() {
        let err = spawn(Path::new(r"C:\does\not\exist\focusbrew-tracker.exe")).unwrap_err();
        assert!(err.contains(EXE_NAME));
    }
}
