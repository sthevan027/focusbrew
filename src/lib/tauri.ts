import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { ActivityConfig, ActivityReportData } from "./activityReport";
import type { CaptureItem, CapturePreview } from "./capture";
import type { Note } from "./note";
import type { AppConfig, CalendarEventView, GithubItem, MonitorChoice, StateSnapshot } from "./types";

export const currentWindowLabel = () => getCurrentWindow().label;

export const getState = () => invoke<StateSnapshot>("get_state");

/**
 * Runs a command from a click without awaiting it. A failure (a task that
 * vanished between render and click, say) is logged instead of becoming an
 * unhandled rejection; the next state-changed brings the UI back in line.
 */
export function fire(call: Promise<unknown>): void {
  call.catch((err) => console.warn("focusbrew:", err));
}

export const addTask = (title: string, day: string) => invoke<StateSnapshot>("add_task", { title, day });
export const toggleTask = (id: string) => invoke<StateSnapshot>("toggle_task", { id });
export const removeTask = (id: string) => invoke<StateSnapshot>("remove_task", { id });
/** The minutes typed into the task's time field; the backend clamps to 5..=180. */
export const setTaskMinutes = (id: string, minutes: number) =>
  invoke<StateSnapshot>("set_task_minutes", { id, minutes });
export const moveTask = (id: string, day: string) => invoke<StateSnapshot>("move_task", { id, day });
/** `text` is "título #projeto"; no tag clears the project. */
export const editTask = (id: string, text: string) => invoke<StateSnapshot>("edit_task", { id, text });
export const reorderTasks = (ids: string[]) => invoke<StateSnapshot>("reorder_tasks", { ids });

export const startTask = (id: string) => invoke<StateSnapshot>("start_task", { id });
export const toggleTimerPause = () => invoke<StateSnapshot>("toggle_pause");
export const stopTimer = () => invoke<StateSnapshot>("stop_timer");
export const mediaPlay = () => invoke<void>("media_play");
export const mediaPause = () => invoke<void>("media_pause");
export const mediaNext = () => invoke<void>("media_next");
export const mediaPrevious = () => invoke<void>("media_previous");

export const updateSettings = (newConfig: AppConfig) =>
  invoke<StateSnapshot>("update_settings", { newConfig });

export const saveGithubToken = (token: string) => invoke<string>("save_github_token", { token });
export const githubGhAvailable = () => invoke<boolean>("github_gh_available");
export const connectGithubWithGh = () => invoke<string>("connect_github_with_gh");
export const clearGithubToken = () => invoke<void>("clear_github_token");
export const googleConnect = () => invoke<StateSnapshot>("google_connect");
export const googleDisconnect = () => invoke<StateSnapshot>("google_disconnect");
export const googleListDayEvents = (day: string) =>
  invoke<CalendarEventView[]>("google_list_day_events", { day });
export const googleImportEvent = (event: CalendarEventView, day: string) =>
  invoke<StateSnapshot>("google_import_event", { event, day });
export const refreshGithub = () => invoke<StateSnapshot>("refresh_github");
export const importGithubItemAsTask = (item: GithubItem, day?: string) =>
  invoke<StateSnapshot>("import_github_item_as_task", {
    title: item.title,
    note: `${item.repository} #${item.number}`,
    url: item.html_url,
    repository: item.repository,
    day: day ?? null,
  });

export const setShortcut = (which: "toggle" | "panel" | "note", text: string) =>
  invoke<StateSnapshot>("set_shortcut", { which, text });
export const setLaunchAtLogin = (enabled: boolean) => invoke<StateSnapshot>("set_launch_at_login", { enabled });
export const listMonitors = () => invoke<MonitorChoice[]>("list_monitors");

/** The panel shortcut was pressed. */
export const onTogglePanel = (cb: () => void) => listen("toggle-panel", () => cb());

export const setWidgetExpanded = (expanded: boolean) =>
  invoke<void>("set_widget_expanded", { expanded });
export const openSettingsWindow = () => invoke<void>("open_settings_window");

export const onStateChanged = (cb: (snapshot: StateSnapshot) => void) =>
  listen<StateSnapshot>("state-changed", (event) => cb(event.payload));

export const listNotes = () => invoke<Note[]>("list_notes");
export const saveNote = (note: Note) => invoke<void>("save_note", { note });
export const deleteNote = (id: string) => invoke<void>("delete_note", { id });
export const saveNoteImage = (dataBase64: string, ext: string) => invoke<string>("save_note_image", { dataBase64, ext });
/** A stored image as a data: URL. */
export const readNoteImage = (file: string) => invoke<string>("read_note_image", { file });
export const readImageFile = (path: string) => invoke<{ ext: string; data_base64: string }>("read_image_file", { path });
/** `null` opens a new note, where the settings say (over the panel or in a window). */
export const openNote = (id: string | null) => invoke<void>("open_note", { id });
export const closeNoteWindow = () => invoke<void>("close_note_window");
export const setNoteOverlayOpen = (open: boolean) => invoke<void>("set_note_overlay_open", { open });

export const onNotesChanged = (cb: () => void) => listen("notes-changed", () => cb());
// The backend sends these to one window ("widget" or "note"). A plain `listen`
// hears every window's events, so both would open the same note: listen on this window only.
/** Show this note (`null` = a new one). */
export const onOpenNote = (cb: (id: string | null) => void) =>
  getCurrentWebviewWindow().listen<string | null>("open-note", (e) => cb(e.payload));
/** The cursor has been off the open panel for a while (the page may have missed the mouseleave). */
export const onCursorOutside = (cb: () => void) => getCurrentWebviewWindow().listen("widget-cursor-outside", () => cb());
export const onNoteFlash = (cb: () => void) => getCurrentWebviewWindow().listen("note-flash", () => cb());
/** A block ran to its end (not stopped early): the theme's end-of-block sound. */
export const onBlockFinished = (cb: () => void) => listen("block-finished", () => cb());

/** What the capture box would do with `text` (nothing is written). */
export const capturePreview = (text: string) => invoke<CapturePreview>("capture_preview", { text });
/** Rejects with a message to show; the box stays open. */
export const captureCommit = (item: CaptureItem) => invoke<StateSnapshot>("capture_commit", { item });
export const openCapture = () => invoke<void>("open_capture");
export const closeCaptureWindow = () => invoke<void>("close_capture_window");
/** Rejects with the reason (e.g. the shortcut is taken by another app); capture then stays off. */
export const setCaptureEnabled = (enabled: boolean) => invoke<StateSnapshot>("set_capture_enabled", { enabled });
/** Only sent when an existing hidden capture window is shown again (a fresh webview just mounts). */
export const onCaptureOpen = (cb: () => void) => getCurrentWebviewWindow().listen("capture-open", () => cb());

export const getActivityReport = (from: Date, to: Date) =>
  invoke<ActivityReportData>("get_activity_report", { from: from.toISOString(), to: to.toISOString() });
export const getActivityConfig = () => invoke<ActivityConfig>("get_activity_config");
export const updateActivityConfig = (patch: { idleThresholdMinutes?: number; retentionDays?: number }) =>
  invoke<ActivityConfig>("update_activity_config", patch);
export const getActivityServiceStatus = () => invoke<"online" | "offline" | "port_in_use">("get_activity_service_status");
