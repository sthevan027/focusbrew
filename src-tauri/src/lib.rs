mod activity_tracking;
mod ai_integration;
mod alerts;
mod autostart;
mod capture;
mod capture_window;
mod commands;
mod config;
mod fsutil;
mod github;
mod google_calendar;
mod google_sync;
mod loadguard;
mod logging;
mod media;
mod note_window;
mod notes;
mod shortcuts;
mod state;
mod tracker;
mod tracker_service;
mod widget;

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tauri::menu::MenuBuilder;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{image::Image, AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::ShortcutState;

use alerts::{Alert, Moment};
use chrono::Timelike;
use state::{AppState, StateSnapshot};
use tracker::timer::TimerStatus;
use tracker::{now_ms, today_key, Finished};


const TRAY_ICON: &[u8] = include_bytes!("../icons/tray/idle.png");

pub struct Shared(pub Mutex<AppState>);

impl Shared {
    /// The state behind the lock. A panic somewhere while it was held must
    /// not take every later command (and the save on exit) down with it.
    pub fn lock(&self) -> MutexGuard<'_, AppState> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn decode_icon(bytes: &[u8]) -> Image<'static> {
    let img = image::load_from_memory(bytes)
        .expect("bundled tray icons must decode")
        .into_rgba8();
    let (width, height) = img.dimensions();
    Image::new_owned(img.into_raw(), width, height)
}

/// The tray tooltip is limited (~127 chars on Windows); keep titles short.
fn short(text: &str) -> String {
    let cut: String = text.chars().take(80).collect();
    if text.chars().count() > 80 {
        format!("{cut}…")
    } else {
        cut
    }
}

fn tooltip_for(state: &AppState) -> String {
    let tracker = &state.tracker;
    let title = tracker
        .timer
        .task_id()
        .and_then(|id| tracker.tasks.iter().find(|t| t.id == id))
        .map(|t| short(&t.title));
    match (tracker.timer.status(), title) {
        (TimerStatus::Running, Some(t)) => format!("focusbrew — {t}"),
        (TimerStatus::Paused, Some(t)) => format!("focusbrew — {t} (pausado)"),
        _ => "focusbrew".to_string(),
    }
}

/// Applies the latest state to the tray tooltip and the widget window, and
/// notifies the front-end. Called after every state change.
pub fn sync_ui(app: &AppHandle, state: &AppState) {
    // Tray and window setters block until the main thread runs them, and
    // callers hold the state mutex here — while the main thread itself locks
    // that mutex (commands, tray menu, hotkey). Waiting would deadlock the UI,
    // so the update is posted to the main thread instead of awaited.
    static LAST_TOOLTIP: Mutex<String> = Mutex::new(String::new());
    let tooltip = tooltip_for(state);
    let tooltip_changed = {
        let mut last = LAST_TOOLTIP.lock().unwrap();
        let changed = *last != tooltip;
        if changed {
            *last = tooltip.clone();
        }
        changed
    };
    let window_layout = widget::window_layout(&state.config);
    let zone = widget::hot_zone(&state.config, state.tracker.timer.status(), state.media.is_some());
    let panel = widget::panel_zone(&state.config);
    let monitor = state.config.monitor.clone();
    let edge = state.config.widget_edge;
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if tooltip_changed {
            if let Some(tray) = handle.tray_by_id("main-tray") {
                let _ = tray.set_tooltip(Some(tooltip));
            }
        }
        widget::apply(&handle, window_layout, zone, panel, monitor.as_deref(), edge);
    });
    let _ = app.emit("state-changed", StateSnapshot::from(state));
}

pub(crate) fn notify(app: &AppHandle, title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;
    let _ = app.notification().builder().title(title).body(body).show();
}

pub(crate) fn notify_finished(app: &AppHandle, done: &Finished) {
    notify(app, "Bloco concluído", &format!("{} · {} min", done.title, done.secs / 60));
}

pub(crate) fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// The panel shortcut: the widget opens (pinned) or closes its panel, and
/// gets the keyboard so Esc and typing work right away.
fn panel_action(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("widget") {
        let _ = window.set_focus();
    }
    let _ = app.emit_to("widget", "toggle-panel", ());
}

/// The note shortcut: a new note, or — with one already open — bring it forward and blink.
fn note_action(app: &AppHandle) {
    if note_window::is_open(app) {
        note_window::focus_and_flash(app);
        return;
    }
    let (placement, visible) = {
        let shared = app.state::<Shared>();
        let state = shared.lock();
        (state.config.note_placement, state.config.widget_visible)
    };
    note_window::open(app, None, note_window::wants_window(placement, visible));
}

/// The capture shortcut: opens the capture box (or brings it forward). A press
/// that arrives after capture was turned off does nothing.
fn capture_action(app: &AppHandle) {
    let enabled = {
        let shared = app.state::<Shared>();
        let enabled = shared.lock().config.capture_enabled;
        enabled
    };
    if enabled {
        capture_window::open(app);
    }
}

fn alert_text(alert: &Alert) -> (String, String) {
    match alert {
        Alert::BeforeEnd { title, mins } => (
            format!("Falta{} {mins} min", if *mins > 1 { "m" } else { "" }),
            title.clone(),
        ),
        Alert::GoalReached { mins } => (
            "Meta do dia batida".to_string(),
            format!("{} de foco hoje", tracker_duration(*mins)),
        ),
        Alert::IdleReminder { mins } => (
            format!("Nada rodando há {mins} min"),
            "Que tal começar a próxima tarefa?".to_string(),
        ),
    }
}

/// "2h", "1h 30min", "45min".
fn tracker_duration(mins: u32) -> String {
    match (mins / 60, mins % 60) {
        (0, m) => format!("{m}min"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}min"),
    }
}

/// What the alerts look at, taken from the state at one tick.
fn check_alerts(state: &mut AppState, now: i64, today: &str) -> Vec<Alert> {
    let tracker = &state.tracker;
    let block = tracker.timer.task_id().map(|id| {
        let title = tracker.tasks.iter().find(|t| t.id == id).map(|t| t.title.clone()).unwrap_or_default();
        (id.to_string(), tracker.timer.planned_secs(), tracker.timer.remaining_secs(now), title)
    });
    let recorded = tracker.log.focus_secs_by_day.get(today).copied().unwrap_or(0);
    let moment = Moment {
        now_ms: now,
        today,
        hour: chrono::Local::now().hour(),
        status: tracker.timer.status(),
        block: block.as_ref().map(|(id, planned, left, title)| (id.as_str(), *planned, *left, title.as_str())),
        focus_today_secs: recorded.saturating_add(tracker.timer.elapsed_secs(now)),
        has_tasks_today: tracker.tasks.iter().any(|t| !t.done && t.day.as_str() <= today),
    };
    state.alerts.check(&state.config, &moment)
}

/// Pause/resume the active block, or start the first open task of today.
fn hotkey_action(app: &AppHandle) {
    let shared = app.state::<Shared>();
    let mut state = shared.lock();
    let (now, today) = (now_ms(), today_key());
    if state.tracker.timer.status() != TimerStatus::Idle {
        state.tracker.toggle_pause(now);
    } else if let Some(id) = state.tracker.first_open_task(&today) {
        let _ = state.tracker.start_task(&id, now, &today);
    } else {
        return;
    }
    state.save_tracker();
    sync_ui(app, &state);
}

/// Once a second: ends the block when its deadline passes and notices the
/// computer sleeping (see `Tracker::tick`).
fn spawn_tick_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            // Read before taking the lock; the SMTC calls block, so keep them off the loop.
            let playing = tauri::async_runtime::spawn_blocking(media::current).await.ok().flatten();
            let now = now_ms();
            let today = today_key();
            let mut to_notify: Option<Finished> = None;
            let alerts;
            {
                let shared = app.state::<Shared>();
                let mut state = shared.lock();
                let last = state.last_tick_ms;
                state.last_tick_ms = now;
                let before = state.tracker.timer.clone();
                let media_changed = state.media != playing;
                if media_changed {
                    state.set_media(playing);
                }
                let finished = state.tracker.tick(now, last, &today);
                if finished.is_some() {
                    state.save_tracker();
                    // The theme's end-of-block sound listens for this (a stopped block does not emit it).
                    let _ = app.emit("block-finished", ());
                    if state.config.notify_on_finish {
                        to_notify = finished.clone();
                    }
                }
                // Midnight (or waking up the next morning) changes "today" for
                // the panel even when nothing else changed.
                let new_day = state.last_day != today;
                if new_day {
                    state.last_day = today.clone();
                }
                if finished.is_some() || state.tracker.timer != before || new_day || media_changed {
                    sync_ui(&app, &state);
                }
                alerts = check_alerts(&mut state, now, &today);
            }
            if let Some(done) = to_notify {
                notify_finished(&app, &done);
            }
            for alert in &alerts {
                let (title, body) = alert_text(alert);
                notify(&app, &title, &body);
            }
        }
    });
}

/// How often the PR/issue list and the heatmap refresh on their own.
const GITHUB_REFRESH_EVERY: Duration = Duration::from_secs(5 * 60);

/// Keeps the GitHub data fresh without anyone opening the GitHub tab: once
/// shortly after launch, then every few minutes while connected.
fn spawn_github_refresh_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        // Let the windows come up first.
        tokio::time::sleep(Duration::from_secs(3)).await;
        loop {
            let connected = {
                let shared = app.state::<Shared>();
                let state = shared.lock();
                state.config.github_login.is_some()
            };
            if connected {
                // Failures land in `github_error`; nothing else to do here.
                let _ = commands::refresh_github_now(&app).await;
            }
            tokio::time::sleep(GITHUB_REFRESH_EVERY).await;
        }
    });
}

const GOOGLE_SYNC_EVERY: Duration = Duration::from_secs(5 * 60);
const GOOGLE_RECONNECT_MESSAGE: &str = "A conexão com o Google expirou. Conecte de novo em Configurações.";

/// Keeps today's Google Agenda sync running while connected (see `refresh_google_now`).
fn spawn_google_sync_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        loop {
            let connected = {
                let shared = app.state::<Shared>();
                let state = shared.lock();
                state.config.google_connected
            };
            if connected {
                if let Err(e) = commands::refresh_google_now(&app).await {
                    let shared = app.state::<Shared>();
                    let mut state = shared.lock();
                    if google_calendar::is_revoked_grant(&e) {
                        // Retrying cannot fix a revoked grant: forget the saved token and ask
                        // for a new connection. Task links stay, so reconnecting resumes the sync.
                        let _ = google_calendar::clear_refresh_token();
                        state.config.google_connected = false;
                        state.google_access_token = None;
                        crate::logging::log_io("save settings", config::save(&state.config));
                        state.google_error = Some(GOOGLE_RECONNECT_MESSAGE.to_string());
                    } else {
                        state.google_error = Some(e);
                    }
                }
            }
            tokio::time::sleep(GOOGLE_SYNC_EVERY).await;
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Keeps the log writer alive during `run`. `App::run` ends the process on
    // exit without dropping this guard, so the last buffered lines may be lost.
    let _log_guard = logging::init();

    // The shortcuts themselves come from the settings and are registered in
    // `setup` (see `shortcuts::apply`); this only routes a press to its action.
    let global_shortcut_plugin = tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            if event.state != ShortcutState::Pressed {
                return;
            }
            match shortcuts::action_for(shortcut) {
                Some(shortcuts::Action::Toggle) => hotkey_action(app),
                Some(shortcuts::Action::Panel) => panel_action(app),
                // Off the event thread: building the note window from here would deadlock on Windows.
                Some(shortcuts::Action::Note) => {
                    let app = app.clone();
                    std::thread::spawn(move || note_action(&app));
                }
                // Same reason: the capture window is built from here.
                Some(shortcuts::Action::Capture) => {
                    let app = app.clone();
                    std::thread::spawn(move || capture_action(&app));
                }
                None => {}
            }
        })
        .build();

    let mut builder = tauri::Builder::default();

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }));
    }

    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(global_shortcut_plugin)
        .manage(Shared(Mutex::new(AppState::load())))
        .manage(notes::NotesShared(Mutex::new(notes::load())))
        .manage(commands::DroppedPaths::default())
        .manage(ai_integration::AiShared::default())
        .manage(tracker_service::TrackerShared::new())
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            ai_integration::commands::get_ai_overview,
            ai_integration::commands::get_ai_report,
            ai_integration::commands::ai_integration_status,
            ai_integration::commands::ai_preview_connect,
            ai_integration::commands::ai_connect,
            ai_integration::commands::ai_disconnect,
            commands::get_activity_report,
            commands::get_activity_config,
            commands::update_activity_config,
            commands::get_activity_service_status,
            commands::media_play,
            commands::media_pause,
            commands::media_next,
            commands::media_previous,
            commands::add_task,
            commands::toggle_task,
            commands::remove_task,
            commands::set_task_minutes,
            commands::move_task,
            commands::edit_task,
            commands::set_shortcut,
            commands::set_launch_at_login,
            commands::list_monitors,
            commands::reorder_tasks,
            commands::start_task,
            commands::toggle_pause,
            commands::stop_timer,
            commands::update_settings,
            commands::save_github_token,
            commands::github_gh_available,
            commands::connect_github_with_gh,
            commands::clear_github_token,
            commands::google_connect,
            commands::google_disconnect,
            commands::google_list_day_events,
            commands::google_import_event,
            commands::refresh_github,
            commands::import_github_item_as_task,
            commands::set_widget_expanded,
            commands::open_settings_window,
            commands::list_notes,
            commands::save_note,
            commands::delete_note,
            commands::save_note_image,
            commands::read_note_image,
            commands::read_image_file,
            commands::open_note,
            commands::close_note_window,
            commands::set_note_overlay_open,
            capture::commands::capture_preview,
            capture::commands::capture_commit,
            capture::commands::open_capture,
            capture::commands::close_capture_window,
            capture::commands::set_capture_enabled,
        ])
        .setup(|app| {
            let handle = app.handle().clone();

            let menu = MenuBuilder::new(app)
                .text("open", "Abrir configurações")
                .text("toggle_widget", "Mostrar/ocultar widget")
                .text("pause", "Pausar/retomar")
                .separator()
                .text("quit", "Sair")
                .build()?;

            TrayIconBuilder::with_id("main-tray")
                .icon(decode_icon(TRAY_ICON))
                .tooltip("focusbrew")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "open" => show_main_window(app),
                    "quit" => app.exit(0),
                    "toggle_widget" => {
                        let shared = app.state::<Shared>();
                        let mut state = shared.lock();
                        state.config.widget_visible = !state.config.widget_visible;
                        crate::logging::log_io("save settings", config::save(&state.config));
                        sync_ui(app, &state);
                    }
                    "pause" => {
                        let shared = app.state::<Shared>();
                        let mut state = shared.lock();
                        state.tracker.toggle_pause(now_ms());
                        sync_ui(app, &state);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                })
                .build(app)?;

            widget::create(app.handle())?;
            {
                let shared = handle.state::<Shared>();
                let mut state = shared.lock();
                // Each on its own: one taken by another app leaves the other
                // working, and the settings say which one needs changing.
                let mut wanted = vec![
                    (shortcuts::Action::Toggle, state.config.shortcut_toggle.clone()),
                    (shortcuts::Action::Panel, state.config.shortcut_panel.clone()),
                    (shortcuts::Action::Note, state.config.shortcut_note.clone()),
                ];
                // Disabled capture = its shortcut is not registered at all.
                if state.config.capture_enabled {
                    wanted.push((shortcuts::Action::Capture, state.config.shortcut_capture.clone()));
                }
                let problems: Vec<String> = wanted
                    .iter()
                    .filter_map(|(action, text)| shortcuts::set(&handle, *action, text).err())
                    .collect();
                state.shortcut_warning = (!problems.is_empty()).then(|| problems.join(" · "));
                // Make the Run key match the setting. When on, always rewrite
                // it: it must point at *this* executable (the app may have moved,
                // or a dev build may have written it).
                if state.config.launch_at_login {
                    let _ = autostart::set(true);
                } else if autostart::is_enabled() {
                    let _ = autostart::set(false);
                }
                sync_ui(&handle, &state);
            }
            spawn_tick_loop(handle.clone());
            widget::spawn_hover_loop(handle.clone());
            spawn_github_refresh_loop(handle.clone());
            tracker_service::spawn_supervisor(handle.clone());
            ai_integration::spawn_monitor(handle.clone());
            spawn_google_sync_loop(handle);
            // Nothing is being edited yet: free the images no note uses.
            {
                let notes = app.state::<notes::NotesShared>();
                let store = notes.lock();
                // A file that was broken or unreadable still refers to its images: keep them.
                if store.may_prune() {
                    notes::prune_images(&store.images_in_use());
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // `read_image_file` only reads what the OS handed over in a drop.
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                window.state::<commands::DroppedPaths>().record(paths);
            }
            // Closing a window just hides it — the app keeps living in the tray.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                window.hide().ok();
                api.prevent_close();
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // Keep the time of a block that is still running when the app
            // goes away ("Sair" in the tray, or the OS shutting it down).
            if let tauri::RunEvent::Exit = event {
                // The tracker goes with the app: nothing is left running after "Sair".
                app_handle.state::<tracker_service::TrackerShared>().shutdown();
                let shared = app_handle.state::<Shared>();
                let mut state = shared.lock();
                state.tracker.stop(now_ms(), &today_key());
                state.save_tracker();
            }
        });
}
