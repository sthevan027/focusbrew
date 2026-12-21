export type WidgetEdge = "top" | "left" | "right";
/** The countdown in the standing bar on the left/right edges. */
export type SideCountStyle = "stacked" | "inline";
export type NotchStyle = "standard" | "minimal";
/** Where a quick note opens: over the panel or in its own window. */
export type NotePlacement = "overlay" | "window";

export interface AppConfig {
  github_login: string | null;
  github_use_gh: boolean;
  default_minutes: number;
  notify_on_finish: boolean;
  notch_style: NotchStyle;
  progress_line: boolean;
  rgb_line: boolean;
  accent_color: string;
  /** Previous / play-pause / next on the notch while a block runs and media plays. */
  notch_media_controls: boolean;
  widget_visible: boolean;
  /** The screen edge the widget is glued to. */
  widget_edge: WidgetEdge;
  /** Stacked ("04" over "56") or one line ("04:56"); only on the left/right edges. */
  side_count_style: SideCountStyle;
  /** Monitor name; null = primary. */
  monitor: string | null;
  /** 0 = off; 1, 2 or 5. */
  notify_before_end_mins: number;
  /** 0 = off; 15, 30 or 60. */
  idle_reminder_mins: number;
  /** 0 = no goal. */
  daily_goal_mins: number;
  shortcut_toggle: string;
  shortcut_panel: string;
  shortcut_note: string;
  /** Where a quick note opens. */
  note_placement: NotePlacement;
  launch_at_login: boolean;
  /** A pinned panel closes by itself after this many idle seconds; 0 = never (15, 30 or 60). */
  panel_autoclose_secs: number;
  google_connected: boolean;
  /** Activity Tracking (local service); off by default, experimental. */
  activity_tracking_enabled: boolean;
  /** AI notices, all on when absent; they only apply with the integration connected. */
  ai_notify_needs_you?: boolean;
  ai_notify_done?: boolean;
  ai_auto_open?: boolean;
  /** Id of the visual theme; "default" is the app's own look. */
  theme: string;
  /** Sounds that come with the theme; a theme with none plays nothing. */
  theme_sounds: boolean;
  /** Capture box; off by default (its shortcut is then not registered). */
  capture_enabled: boolean;
  shortcut_capture: string;
}

export interface CalendarEventView {
  id: string;
  title: string;
  start_ms: number;
  end_ms: number;
  updated_ms: number;
}

export interface MonitorChoice {
  name: string;
  label: string;
}

export type TimerStatus = "idle" | "running" | "paused";

export interface TimerView {
  status: TimerStatus;
  task_id: string | null;
  planned_secs: number;
  remaining_secs: number;
  /** Epoch ms when a running block ends; 0 unless running. */
  deadline_ms: number;
}

export type TaskSource = "manual" | "github" | "google_calendar";

export interface Task {
  id: string;
  title: string;
  note: string | null;
  minutes: number;
  done: boolean;
  created_at: string;
  source: TaskSource;
  spent_secs: number;
  /** "AAAA-MM-DD" the task is planned for. */
  day: string;
  /** Epoch ms when it was checked off; null while open. */
  done_at: number | null;
  project: string | null;
  /** The PR/issue it came from. */
  url: string | null;
  google_event_id: string | null;
  updated_at: number;
}

/** One block of work that ended (title/project as they were then). */
export interface Session {
  task_id: string;
  title: string;
  project: string | null;
  /** Local date the block ended on. */
  day: string;
  ended_ms: number;
  secs: number;
}

export interface GithubItem {
  number: number;
  title: string;
  html_url: string;
  repository: string;
  is_pull_request: boolean;
  updated_at: string;
}

/** Something done on GitHub, on a local day. */
export interface GithubEvent {
  day: string;
  /** "push", "pr_opened", "pr_merged", "pr_closed", "pr_reopened",
   *  "issue_opened", "issue_closed", "issue_reopened" or "review". */
  kind: string;
  repo: string;
  number: number | null;
  title: string | null;
  count: number;
  at: string;
}

export type GithubTokenSource = "gh" | "manual";

export type MediaStatus = "playing" | "paused";

/** What Windows is playing (SMTC), from any app. */
export interface MediaView {
  title: string;
  artist: string;
  /** A `data:` URL of the cover, or null when the app sends none. */
  cover_data_url: string | null;
  position_secs: number;
  duration_secs: number;
  status: MediaStatus;
}

export interface StateSnapshot {
  tasks: Task[];
  timer: TimerView;
  /** "AAAA-MM-DD" -> seconds of focus that ended on that day. */
  focus_secs_by_day: Record<string, number>;
  /** Blocks of the last 42 days. */
  sessions: Session[];
  /** The backend's local date, "AAAA-MM-DD". */
  today: string;
  config: AppConfig;
  github_items: GithubItem[];
  github_error: string | null;
  github_days: Record<string, number>;
  github_events: GithubEvent[];
  github_source: GithubTokenSource | null;
  /** A configured shortcut another app holds (so it is not active). */
  shortcut_warning: string | null;
  google_connected: boolean;
  google_error: string | null;
  google_last_sync_ms: number;
  media: MediaView | null;
}
