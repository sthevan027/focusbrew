use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::loadguard::{self, Loaded};
use crate::tracker::tasks::{clamp_minutes, DEFAULT_MINUTES};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// GitHub login cached after the token is validated, used to build search queries.
    pub github_login: Option<String>,
    /// Use the GitHub CLI's login (`gh auth token`) before the saved token.
    /// Turned off by "Desconectar" so gh doesn't silently reconnect.
    #[serde(default = "default_true")]
    pub github_use_gh: bool,
    /// A Google account is connected (its refresh token lives in the keyring).
    pub google_connected: bool,
    /// Minutes given to a new task.
    pub default_minutes: u32,
    /// Notification when a block runs to its end.
    pub notify_on_finish: bool,
    pub notch_style: NotchStyle,
    /// Previous / play-pause / next on the notch while a block runs and media plays.
    #[serde(default = "default_true")]
    pub notch_media_controls: bool,
    /// The line that fills around the widget while a block runs.
    pub progress_line: bool,
    /// Rainbow instead of the accent color on that line.
    pub rgb_line: bool,
    /// "#RRGGBB"; invalid values are replaced by `DEFAULT_ACCENT`.
    pub accent_color: String,
    pub widget_visible: bool,
    /// The screen edge the widget is glued to.
    pub widget_edge: WidgetEdge,
    /// The countdown's look in the standing bar (only on the left/right edges).
    pub side_count_style: SideCountStyle,
    /// Name of the monitor the widget sits on; `None` or not found = primary.
    pub monitor: Option<String>,
    /// Heads-up this many minutes before a block ends (0 = off; 1, 2 or 5).
    pub notify_before_end_mins: u32,
    /// Nudge after this many minutes with no block running while there are
    /// tasks for today (0 = off; 15, 30 or 60). Only 08h–20h.
    pub idle_reminder_mins: u32,
    /// Minutes of focus to aim for each day (0 = no goal; at most 12 h).
    pub daily_goal_mins: u32,
    /// Pause/resume or start the first task.
    pub shortcut_toggle: String,
    /// Open/close the panel, pinned.
    pub shortcut_panel: String,
    /// Open a new quick note.
    pub shortcut_note: String,
    /// Where a note opens: over the panel or in its own window.
    pub note_placement: NotePlacement,
    /// Windows notification when a Claude session needs the person. Like the two
    /// below, it only matters with the AI integration connected.
    pub ai_notify_needs_you: bool,
    /// Windows notification when a Claude session finishes or fails.
    pub ai_notify_done: bool,
    /// The widget opens by itself when a session needs the person.
    pub ai_auto_open: bool,
    /// Start focusbrew when Windows starts.
    pub launch_at_login: bool,
    /// A pinned panel closes by itself after this many seconds without any
    /// interaction (0 = never; 15, 30 or 60).
    pub panel_autoclose_secs: u32,
    /// Activity Tracking (the local service on 127.0.0.1): off by default, an
    /// experimental feature. Off = no section in Settings, no summary in the
    /// panel and no call to the service.
    pub activity_tracking_enabled: bool,
    /// Id of the visual theme; "default" is the app's own look. Unknown or
    /// malformed ids are replaced by "default" on save.
    pub theme: String,
    /// Sounds that come with the theme (blinks, mouth, end of block). On by default;
    /// a theme with no sounds plays nothing either way.
    pub theme_sounds: bool,
    /// The voice/text capture box: off by default. Off = its global shortcut
    /// is not registered at all.
    pub capture_enabled: bool,
    /// Open the capture box.
    pub shortcut_capture: String,
}

pub const DEFAULT_SHORTCUT_TOGGLE: &str = "CommandOrControl+Shift+Space";
pub const DEFAULT_SHORTCUT_PANEL: &str = "CommandOrControl+Shift+Alt+Space";
pub const DEFAULT_SHORTCUT_NOTE: &str = "CommandOrControl+Alt+KeyN";
pub const DEFAULT_SHORTCUT_CAPTURE: &str = "CommandOrControl+Alt+KeyJ";
pub const BEFORE_END_CHOICES: [u32; 4] = [0, 1, 2, 5];
pub const IDLE_REMINDER_CHOICES: [u32; 4] = [0, 15, 30, 60];
pub const MAX_DAILY_GOAL_MINS: u32 = 12 * 60;
pub const AUTOCLOSE_CHOICES: [u32; 4] = [0, 15, 30, 60];

fn default_true() -> bool {
    true
}

/// Where a quick note opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotePlacement {
    /// Over the widget's panel, hanging from the screen edge.
    #[default]
    Overlay,
    /// In its own window, centered on the monitor.
    Window,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotchStyle {
    /// Countdown on the left, task name on the right.
    #[default]
    Standard,
    /// Only the box and the progress line.
    Minimal,
}

impl AppConfig {
    /// The size is fixed by the notch style: Standard is the medium size, Minimal the small one.
    pub fn scale_factor(&self) -> f64 {
        match self.notch_style {
            NotchStyle::Standard => 1.0,
            NotchStyle::Minimal => 0.85,
        }
    }
}

/// Which screen edge the widget is glued to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WidgetEdge {
    /// Top of the screen, centered (the original placement).
    #[default]
    Top,
    /// Left edge, centered in height.
    Left,
    /// Right edge, centered in height.
    Right,
}

/// How the countdown looks in the standing bar on the left/right edges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SideCountStyle {
    /// Minutes over seconds ("04" above "56"), a narrow bar.
    #[default]
    Stacked,
    /// One line ("04:56"), a slightly wider bar.
    Inline,
}

pub const DEFAULT_ACCENT: &str = "#0A84FF";

/// "#rrggbb" in any case (and surrounding spaces) -> "#RRGGBB"; anything else -> `None`.
pub fn normalize_hex(raw: &str) -> Option<String> {
    let hex = raw.trim().strip_prefix('#')?;
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("#{}", hex.to_ascii_uppercase()))
    } else {
        None
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            github_login: None,
            github_use_gh: true,
            google_connected: false,
            default_minutes: DEFAULT_MINUTES,
            notify_on_finish: true,
            notch_style: NotchStyle::default(),
            progress_line: true,
            rgb_line: false,
            accent_color: DEFAULT_ACCENT.to_string(),
            notch_media_controls: true,
            widget_visible: true,
            widget_edge: WidgetEdge::default(),
            side_count_style: SideCountStyle::default(),
            monitor: None,
            notify_before_end_mins: 0,
            idle_reminder_mins: 0,
            daily_goal_mins: 0,
            shortcut_toggle: DEFAULT_SHORTCUT_TOGGLE.to_string(),
            shortcut_panel: DEFAULT_SHORTCUT_PANEL.to_string(),
            shortcut_note: DEFAULT_SHORTCUT_NOTE.to_string(),
            note_placement: NotePlacement::default(),
            ai_notify_needs_you: true,
            ai_notify_done: true,
            ai_auto_open: true,
            launch_at_login: false,
            panel_autoclose_secs: 0,
            activity_tracking_enabled: false,
            theme: DEFAULT_THEME.to_string(),
            theme_sounds: true,
            capture_enabled: false,
            shortcut_capture: DEFAULT_SHORTCUT_CAPTURE.to_string(),
        }
    }
}

/// The built-in theme that changes nothing.
pub const DEFAULT_THEME: &str = "default";

/// A theme id is 1 to 40 characters: lowercase letters, digits and hyphens.
/// Anything else (empty, a path, spaces) is the default theme.
fn normalize_theme_id(raw: &str) -> String {
    let id = raw.trim();
    let valid = (1..=40).contains(&id.len())
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-');
    if valid { id.to_string() } else { DEFAULT_THEME.to_string() }
}

fn or_default(value: String, default: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() { default.to_string() } else { trimmed.to_string() }
}

impl AppConfig {
    /// Brings values into their allowed range (called on load and on every
    /// save from the settings window).
    pub fn normalized(mut self) -> Self {
        self.default_minutes = clamp_minutes(self.default_minutes);
        self.accent_color =
            normalize_hex(&self.accent_color).unwrap_or_else(|| DEFAULT_ACCENT.to_string());
        if !BEFORE_END_CHOICES.contains(&self.notify_before_end_mins) {
            self.notify_before_end_mins = 0;
        }
        if !IDLE_REMINDER_CHOICES.contains(&self.idle_reminder_mins) {
            self.idle_reminder_mins = 0;
        }
        self.daily_goal_mins = self.daily_goal_mins.min(MAX_DAILY_GOAL_MINS);
        if !AUTOCLOSE_CHOICES.contains(&self.panel_autoclose_secs) {
            self.panel_autoclose_secs = 0;
        }
        self.theme = normalize_theme_id(&self.theme);
        self.shortcut_toggle = or_default(self.shortcut_toggle, DEFAULT_SHORTCUT_TOGGLE);
        self.shortcut_panel = or_default(self.shortcut_panel, DEFAULT_SHORTCUT_PANEL);
        self.shortcut_note = or_default(self.shortcut_note, DEFAULT_SHORTCUT_NOTE);
        self.shortcut_capture = or_default(self.shortcut_capture, DEFAULT_SHORTCUT_CAPTURE);
        self.monitor = self.monitor.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
        self
    }
}

/// Reads a settings file's text; anything unreadable becomes the defaults.
#[cfg(test)] // kept for the old-file tests; loading uses the strict path
pub fn parse(raw: &str) -> AppConfig {
    serde_json::from_str::<AppConfig>(raw).unwrap_or_default().normalized()
}

fn config_path() -> PathBuf {
    let dirs = directories::ProjectDirs::from("com", "sthevandev", "focusbrew")
        .expect("could not resolve app data directory");
    let dir = dirs.config_dir();
    fs::create_dir_all(dir).ok();
    dir.join("settings.json")
}

fn parse_config(raw: &str) -> Result<AppConfig, serde_json::Error> {
    serde_json::from_str::<AppConfig>(raw).map(AppConfig::normalized)
}

/// Reads `path`. Missing or blank file = defaults. A corrupt one is moved aside
/// (never erased); one that can't be read, or can't be moved aside, comes back
/// `writable: false` and must not be saved over. Values are normalized.
pub fn load_from(path: &Path, stamp_ms: i64) -> Loaded<AppConfig> {
    loadguard::load_guarded(path, stamp_ms, "settings", &parse_config, &crate::fsutil::quarantine)
}

/// Process-wide on purpose: `save` is a free function with no state to hang
/// this on. Set by `load()` (settings file unreadable and not moved aside),
/// cleared by `save` once `recheck_writable` says the file is safe. Private.
static SETTINGS_BLOCKED: AtomicBool = AtomicBool::new(false);

pub fn load() -> AppConfig {
    let loaded = load_from(&config_path(), chrono::Utc::now().timestamp_millis());
    SETTINGS_BLOCKED.store(!loaded.writable, Ordering::SeqCst);
    loaded.value
}

pub fn save_to(path: &Path, config: &AppConfig) -> std::io::Result<()> {
    let raw = serde_json::to_string_pretty(config)?;
    crate::fsutil::write_atomic(path, raw.as_bytes())
}

/// Skipped (and logged) while the settings file is blocked, see `SETTINGS_BLOCKED`.
pub fn save(config: &AppConfig) -> std::io::Result<()> {
    let path = config_path();
    loadguard::save_unless_blocked(
        "settings",
        &path,
        &SETTINGS_BLOCKED,
        &|| loadguard::recheck_writable(&path, &parse_config, &crate::fsutil::quarantine),
        || save_to(&path, config),
    )
}

pub fn data_dir() -> PathBuf {
    let dirs = directories::ProjectDirs::from("com", "sthevandev", "focusbrew")
        .expect("could not resolve app data directory");
    let dir = dirs.data_dir().to_path_buf();
    fs::create_dir_all(&dir).ok();
    dir
}

/// Machine-local data (logs): `%LOCALAPPDATA%`, unlike `data_dir()` which roams.
/// Never panics: `None` when the directory cannot be resolved.
pub fn try_local_data_dir() -> Option<PathBuf> {
    let dirs = directories::ProjectDirs::from("com", "sthevandev", "focusbrew")?;
    let dir = dirs.data_local_dir().to_path_buf();
    fs::create_dir_all(&dir).ok();
    Some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_defaults_to_the_app_look_with_sounds_on() {
        let c = AppConfig::default();
        assert_eq!(c.theme, "default");
        assert!(c.theme_sounds);
    }

    // A settings file from before themes: the theme gets its default, nothing else moves.
    #[test]
    fn a_settings_file_without_theme_fields_keeps_its_values() {
        let c = parse(r##"{"accent_color":"#112233","rgb_line":true}"##);
        assert_eq!(c.theme, "default");
        assert!(c.theme_sounds);
        assert_eq!(c.accent_color, "#112233");
        assert!(c.rgb_line);
    }

    #[test]
    fn a_saved_theme_id_is_kept() {
        let c = parse(r##"{"theme":"halloween-abobora","theme_sounds":false}"##).normalized();
        assert_eq!(c.theme, "halloween-abobora");
        assert!(!c.theme_sounds);
    }

    #[test]
    fn a_malformed_theme_id_falls_back_to_default() {
        let long = "a".repeat(41);
        for bad in ["", "   ", "../etc", "Halloween", "tem espaço", "-x", long.as_str()] {
            let c = AppConfig { theme: bad.to_string(), ..AppConfig::default() }.normalized();
            assert_eq!(c.theme, "default", "input: {bad:?}");
        }
    }

    #[test]
    fn try_local_data_dir_resolves() {
        assert!(try_local_data_dir().is_some());
    }

    fn temp_dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn corrupt_settings_file_is_quarantined_not_erased() {
        let dir = temp_dir();
        let p = dir.join("settings.json");
        fs::write(&p, "{\"x\"").unwrap();
        assert_eq!(load_from(&p, 42).value.accent_color, DEFAULT_ACCENT);
        assert!(!p.exists());
        assert_eq!(fs::read_to_string(dir.join("settings.corrupt-42.json")).unwrap(), "{\"x\"");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_settings_file_is_default_without_quarantine() {
        let dir = temp_dir();
        let p = dir.join("settings.json");
        assert_eq!(load_from(&p, 42).value.default_minutes, 25);
        fs::write(&p, "  ").unwrap();
        assert_eq!(load_from(&p, 42).value.default_minutes, 25);
        assert!(p.exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_non_utf8_settings_file_is_quarantined_and_writable() {
        let dir = temp_dir();
        let p = dir.join("settings.json");
        fs::write(&p, [0xff, 0xfe]).unwrap();
        let l = load_from(&p, 5);
        assert!(l.writable);
        assert!(!p.exists());
        assert_eq!(fs::read(dir.join("settings.corrupt-5.json")).unwrap(), vec![0xff, 0xfe]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_save_leaves_no_tmp_and_load_from_keeps_normalizing() {
        let dir = temp_dir();
        let p = dir.join("settings.json");
        save_to(&p, &AppConfig { default_minutes: 5000, accent_color: "#ff9f0a".into(), ..AppConfig::default() }).unwrap();
        assert!(!dir.join("settings.json.tmp").exists());
        let c = load_from(&p, 1).value;
        assert_eq!((c.default_minutes, c.accent_color.as_str()), (180, "#FF9F0A"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn github_use_gh_defaults_to_true() {
        assert!(AppConfig::default().github_use_gh);
    }

    #[test]
    fn the_new_settings_have_the_agreed_defaults() {
        let c = AppConfig::default();
        assert_eq!(c.default_minutes, 25);
        assert!(c.notify_on_finish);
        assert_eq!(c.notch_style, NotchStyle::Standard);
        assert!(c.progress_line);
        assert!(!c.rgb_line);
        assert_eq!(c.accent_color, "#0A84FF");
        assert!(c.notch_media_controls);
        assert!(c.widget_visible);
    }

    // The file focusbrew 0.1.x wrote: old fields only.
    #[test]
    fn a_0_1_settings_file_keeps_its_values_and_gets_the_new_defaults() {
        let raw = r##"{
            "monitored_processes": ["Code.exe"], "blocked_apps": ["Discord.exe"],
            "poll_interval_secs": 3, "focus_auto_enable": false,
            "block_apps_enabled": true, "dnd_enabled": false,
            "timer": { "focus_minutes": 25, "break_minutes": 5, "auto_start": true },
            "github_login": "someone", "ring_color": "#ff0000", "github_use_gh": false
        }"##;
        let c = parse(raw);
        assert_eq!(c.github_login.as_deref(), Some("someone"));
        assert!(!c.github_use_gh);
        assert_eq!(c.accent_color, "#0A84FF");
        assert_eq!(c.default_minutes, 25);
    }

    #[test]
    fn activity_tracking_is_off_for_old_files_and_by_default() {
        assert!(!AppConfig::default().activity_tracking_enabled);
        assert!(!parse(r##"{"accent_color":"#112233"}"##).activity_tracking_enabled);
        assert!(parse(r##"{"activity_tracking_enabled":true}"##).activity_tracking_enabled);
    }

    #[test]
    fn the_ai_notices_and_auto_open_are_on_for_old_files() {
        for c in [AppConfig::default(), parse(r##"{"accent_color":"#112233"}"##)] {
            assert!(c.ai_notify_needs_you && c.ai_notify_done && c.ai_auto_open);
        }
        let off = parse(r##"{"ai_notify_needs_you":false,"ai_notify_done":false,"ai_auto_open":false}"##);
        assert!(!off.ai_notify_needs_you && !off.ai_notify_done && !off.ai_auto_open);
    }

    #[test]
    fn a_partial_file_fills_the_rest_with_defaults() {
        let c = parse(r##"{"accent_color":"#112233","rgb_line":true}"##);
        assert_eq!(c.accent_color, "#112233");
        assert!(c.rgb_line);
        assert_eq!(c.default_minutes, 25);
        assert!(c.progress_line);
    }

    // Review focus: truncated / empty / garbage settings must not panic.
    #[test]
    fn empty_or_corrupted_files_become_the_defaults() {
        for raw in ["", "garbage", "{", "[1,2]", "{\"default_minutes\":\"x\"}"] {
            let c = parse(raw);
            assert_eq!(c.accent_color, "#0A84FF", "input: {raw:?}");
            assert_eq!(c.default_minutes, 25, "input: {raw:?}");
        }
    }

    #[test]
    fn an_invalid_accent_falls_back_to_the_default() {
        for bad in ["red", "#12345", "#1234567", "#GGGGGG", "", "0A84FF", "#0A84F"] {
            let c = AppConfig { accent_color: bad.to_string(), ..AppConfig::default() }.normalized();
            assert_eq!(c.accent_color, "#0A84FF", "input: {bad:?}");
        }
    }

    #[test]
    fn a_valid_accent_is_written_in_upper_case() {
        let c = AppConfig { accent_color: " #ff9f0a ".to_string(), ..AppConfig::default() }.normalized();
        assert_eq!(c.accent_color, "#FF9F0A");
    }

    #[test]
    fn default_minutes_are_clamped() {
        let low = AppConfig { default_minutes: 0, ..AppConfig::default() }.normalized();
        let high = AppConfig { default_minutes: 5000, ..AppConfig::default() }.normalized();
        assert_eq!((low.default_minutes, high.default_minutes), (5, 180));
    }

    #[test]
    fn the_size_follows_the_notch_style() {
        let standard = AppConfig { notch_style: NotchStyle::Standard, ..AppConfig::default() };
        let minimal = AppConfig { notch_style: NotchStyle::Minimal, ..AppConfig::default() };
        assert_eq!(standard.scale_factor(), 1.0);
        assert_eq!(minimal.scale_factor(), 0.85);
    }

    #[test]
    fn an_old_config_with_a_widget_scale_still_loads() {
        let old = r#"{"widget_scale":"large","notch_style":"minimal"}"#;
        let c: AppConfig = serde_json::from_str(old).unwrap();
        assert_eq!(c.notch_style, NotchStyle::Minimal);
        assert_eq!(c.scale_factor(), 0.85);
    }

    #[test]
    fn the_v0_3_settings_have_safe_defaults() {
        let c = AppConfig::default();
        assert_eq!(c.monitor, None);
        assert_eq!(c.notify_before_end_mins, 0);
        assert_eq!(c.idle_reminder_mins, 0);
        assert_eq!(c.daily_goal_mins, 0);
        assert_eq!(c.shortcut_toggle, "CommandOrControl+Shift+Space");
        assert_eq!(c.shortcut_panel, "CommandOrControl+Shift+Alt+Space");
        assert!(!c.launch_at_login);
        // a 0.2 file has none of them
        let old = parse(r##"{"accent_color":"#112233"}"##);
        assert_eq!(old.shortcut_toggle, "CommandOrControl+Shift+Space");
        assert_eq!(old.daily_goal_mins, 0);
    }

    #[test]
    fn alert_settings_snap_to_the_offered_choices() {
        let c = AppConfig {
            notify_before_end_mins: 3,
            idle_reminder_mins: 45,
            daily_goal_mins: 5000,
            ..AppConfig::default()
        }
        .normalized();
        assert_eq!(c.notify_before_end_mins, 0, "3 is not offered");
        assert_eq!(c.idle_reminder_mins, 0, "45 is not offered");
        assert_eq!(c.daily_goal_mins, 720, "at most 12 h");
        let ok = AppConfig { notify_before_end_mins: 5, idle_reminder_mins: 30, daily_goal_mins: 240, ..AppConfig::default() }
            .normalized();
        assert_eq!((ok.notify_before_end_mins, ok.idle_reminder_mins, ok.daily_goal_mins), (5, 30, 240));
    }

    #[test]
    fn blank_shortcuts_and_monitor_fall_back() {
        let c = AppConfig {
            shortcut_toggle: "  ".into(),
            shortcut_panel: String::new(),
            monitor: Some(" ".into()),
            ..AppConfig::default()
        }
        .normalized();
        assert_eq!(c.shortcut_toggle, DEFAULT_SHORTCUT_TOGGLE);
        assert_eq!(c.shortcut_panel, DEFAULT_SHORTCUT_PANEL);
        assert_eq!(c.monitor, None);
    }

    #[test]
    fn the_enums_are_written_in_lower_case() {
        assert_eq!(serde_json::to_string(&NotchStyle::Minimal).unwrap(), "\"minimal\"");
    }

    #[test]
    fn the_widget_defaults_to_the_top_edge() {
        assert_eq!(AppConfig::default().widget_edge, WidgetEdge::Top);
    }

    // Review focus: a file written before this setting existed.
    #[test]
    fn a_file_without_widget_edge_opens_on_the_top_and_keeps_the_rest() {
        let c = parse(r##"{"accent_color":"#112233","daily_goal_mins":90}"##);
        assert_eq!(c.widget_edge, WidgetEdge::Top);
        assert_eq!(c.accent_color, "#112233");
        assert_eq!(c.daily_goal_mins, 90);
    }

    #[test]
    fn the_pinned_panel_does_not_close_by_itself_unless_asked() {
        assert_eq!(AppConfig::default().panel_autoclose_secs, 0);
        assert_eq!(parse(r##"{"accent_color":"#112233"}"##).panel_autoclose_secs, 0);
    }

    #[test]
    fn the_panel_autoclose_snaps_to_the_offered_choices() {
        for ok in [0, 15, 30, 60] {
            let c = AppConfig { panel_autoclose_secs: ok, ..AppConfig::default() }.normalized();
            assert_eq!(c.panel_autoclose_secs, ok);
        }
        for bad in [1, 20, 45, 61, 3600] {
            let c = AppConfig { panel_autoclose_secs: bad, ..AppConfig::default() }.normalized();
            assert_eq!(c.panel_autoclose_secs, 0, "{bad} is not offered");
        }
    }

    #[test]
    fn the_side_countdown_defaults_to_stacked_and_old_files_get_it() {
        assert_eq!(AppConfig::default().side_count_style, SideCountStyle::Stacked);
        let c = parse(r##"{"widget_edge":"left","accent_color":"#112233"}"##);
        assert_eq!(c.side_count_style, SideCountStyle::Stacked);
        assert_eq!(c.widget_edge, WidgetEdge::Left);
    }

    #[test]
    fn the_side_countdown_style_is_written_in_lower_case_and_read_back() {
        for (style, text) in [(SideCountStyle::Stacked, "stacked"), (SideCountStyle::Inline, "inline")] {
            let raw = format!(r#"{{"side_count_style":"{text}"}}"#);
            assert_eq!(parse(&raw).side_count_style, style);
            let json =
                serde_json::to_string(&AppConfig { side_count_style: style, ..AppConfig::default() }).unwrap();
            assert!(json.contains(&format!("\"side_count_style\":\"{text}\"")), "{json}");
        }
    }

    #[test]
    fn the_edge_is_written_in_lower_case_and_read_back() {
        for (edge, text) in
            [(WidgetEdge::Top, "top"), (WidgetEdge::Left, "left"), (WidgetEdge::Right, "right")]
        {
            let raw = format!(r#"{{"widget_edge":"{text}"}}"#);
            assert_eq!(parse(&raw).widget_edge, edge);
            let json = serde_json::to_string(&AppConfig { widget_edge: edge, ..AppConfig::default() }).unwrap();
            assert!(json.contains(&format!("\"widget_edge\":\"{text}\"")), "{json}");
        }
    }

    #[test]
    fn the_note_settings_have_safe_defaults_and_old_files_get_them() {
        let c = AppConfig::default();
        assert_eq!(c.shortcut_note, "CommandOrControl+Alt+KeyN");
        assert_eq!(c.note_placement, NotePlacement::Overlay);
        let old = parse(r##"{"accent_color":"#112233"}"##);
        assert_eq!(old.shortcut_note, DEFAULT_SHORTCUT_NOTE);
        assert_eq!(old.note_placement, NotePlacement::Overlay);
    }

    #[test]
    fn the_note_placement_is_written_in_lower_case_and_read_back() {
        for (placement, text) in [(NotePlacement::Overlay, "overlay"), (NotePlacement::Window, "window")] {
            let raw = format!(r#"{{"note_placement":"{text}"}}"#);
            assert_eq!(parse(&raw).note_placement, placement);
            let json = serde_json::to_string(&AppConfig { note_placement: placement, ..AppConfig::default() }).unwrap();
            assert!(json.contains(&format!("\"note_placement\":\"{text}\"")), "{json}");
        }
    }

    #[test]
    fn a_blank_note_shortcut_falls_back_to_the_default() {
        let c = AppConfig { shortcut_note: "  ".into(), ..AppConfig::default() }.normalized();
        assert_eq!(c.shortcut_note, DEFAULT_SHORTCUT_NOTE);
    }

    #[test]
    fn capture_fields_default_off() {
        let c = AppConfig::default();
        assert!(!c.capture_enabled);
        assert_eq!(c.shortcut_capture, "CommandOrControl+Alt+KeyJ");
        let blank = AppConfig { shortcut_capture: "  ".into(), ..AppConfig::default() }.normalized();
        assert_eq!(blank.shortcut_capture, DEFAULT_SHORTCUT_CAPTURE);
    }

    #[test]
    fn an_old_settings_file_loads_with_capture_defaults() {
        let dir = temp_dir();
        let p = dir.join("settings.json");
        fs::write(&p, r##"{"accent_color":"#112233","shortcut_note":"Alt+F9"}"##).unwrap();
        let l = load_from(&p, 1);
        assert!(l.writable);
        assert_eq!(l.value.accent_color, "#112233");
        assert_eq!(l.value.shortcut_note, "Alt+F9");
        assert!(!l.value.capture_enabled);
        assert_eq!(l.value.shortcut_capture, DEFAULT_SHORTCUT_CAPTURE);
        let _ = fs::remove_dir_all(&dir);
    }
}
