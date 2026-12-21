// What the AI integration tells the front end, and the pure rules on top of it.
// The names match the Rust DTOs (brief of phase 1b, section 4).

export type AiState = "working" | "waiting_you" | "done" | "error" | "stopped" | "no_signal";

export interface AiSession {
  session_id: string;
  name: string;
  cwd: string;
  state: AiState;
  started_at: string;
  ended_at: string | null;
  /** Time working only, up to `AiOverview.updated_at`. */
  ai_elapsed_ms: number;
  last_tool: string | null;
}

export interface AiPending {
  request_id: string;
  session_id: string;
  name: string;
  kind: "permission" | "question";
  tool_name: string;
  created_at: string;
}

export interface AiOverview {
  enabled: boolean;
  service: "online" | "offline" | "port_in_use" | "unauthorized";
  most_urgent: AiState | null;
  /** Without the stopped ones. */
  sessions: AiSession[];
  /** Oldest first. */
  pending: AiPending[];
  updated_at: string;
}

export type AiTarget = { kind: "claude_user" } | { kind: "folder"; path: string };

export interface AiIntegrationTarget {
  target: AiTarget;
  label: string | null;
  status: "connected" | "disconnected" | "needs_repair";
}

export interface AiIntegrationStatus {
  targets: AiIntegrationTarget[];
}

export interface AiConnectPreview {
  file: string;
  creates_file: boolean;
  events: string[];
  backup_file: string | null;
  warnings: string[];
}

/** JSON of the service's `GET /api/ai/report`. */
export interface AiReportData {
  period: { from: string; to: string };
  summary: { ai_time_ms: number; sessions_count: number; errors_count: number };
  by_project: { cwd: string; ai_time_ms: number; sessions: number; errors: number }[];
  by_tool: { tool_name: string; calls: number; ai_time_ms: number }[];
  sessions: {
    session_id: string;
    cwd: string;
    started_at: string;
    ended_at: string;
    ai_elapsed_ms: number;
    ai_waiting_ms: number;
    state: AiState;
  }[];
}

export const STATE_LABEL: Record<AiState, string> = {
  working: "Trabalhando",
  waiting_you: "Esperando você",
  done: "Terminou",
  error: "Com erro",
  stopped: "Parada",
  no_signal: "Sem sinal",
};

/** Lower is more urgent. */
const URGENCY: Record<AiState, number> = { waiting_you: 0, error: 1, working: 2, done: 3, no_signal: 4, stopped: 5 };

export type IndicatorState = "waiting_you" | "error" | "working" | "done";

/** What the closed widget shows, or null for nothing (off, service away, nothing to tell). */
export function indicatorOf(overview: AiOverview | null): { state: IndicatorState; count: number } | null {
  if (!overview?.enabled || overview.service !== "online") return null;
  const state = overview.most_urgent;
  if (state !== "waiting_you" && state !== "error" && state !== "working" && state !== "done") return null;
  return { state, count: state === "waiting_you" ? overview.pending.length : 0 };
}

/** The requests that can be shown right now. */
export function pendingOf(overview: AiOverview | null): AiPending[] {
  return overview?.enabled && overview.service === "online" ? overview.pending : [];
}

export function undismissed(pending: AiPending[], dismissed: ReadonlySet<string>): AiPending[] {
  return pending.filter((p) => !dismissed.has(p.request_id));
}

/** Says what is being asked, never the command or the question itself. */
export function requestText(p: Pick<AiPending, "kind" | "tool_name">): string {
  if (p.kind === "question") return "fez uma pergunta";
  return p.tool_name ? `pediu permissão para usar ${p.tool_name}` : "pediu permissão";
}

/**
 * What to do with requests that were not announced yet. Each one opens the
 * widget once: "open" opens it from closed, "hold" keeps the already open panel
 * from closing, "seen" only marks them (the automatic opening is off), and
 * "wait" leaves them for later (a note is being written, or the widget is hidden).
 */
export function alertStep(s: {
  fresh: number;
  autoOpen: boolean;
  visible: boolean;
  noteOpen: boolean;
  panelOpen: boolean;
}): "none" | "seen" | "wait" | "open" | "hold" {
  if (s.fresh === 0) return "none";
  if (!s.autoOpen) return "seen";
  if (!s.visible || s.noteOpen) return "wait";
  return s.panelOpen ? "hold" : "open";
}

/** Working time as of `now`: a working session keeps counting since the last update. */
export function elapsedMs(session: AiSession, updatedAt: string, now: number): number {
  const since = Date.parse(updatedAt);
  const extra = session.state === "working" && Number.isFinite(since) ? Math.max(0, now - since) : 0;
  return session.ai_elapsed_ms + extra;
}

/** Most urgent first, then the oldest. */
export function sortSessions(sessions: AiSession[]): AiSession[] {
  return [...sessions].sort(
    (a, b) => URGENCY[a.state] - URGENCY[b.state] || a.started_at.localeCompare(b.started_at),
  );
}

/** "12s", "3min 05s", "1h 02min". */
export function formatElapsed(ms: number): string {
  const secs = Math.max(0, Math.floor(ms / 1000));
  const pad = (n: number) => String(n).padStart(2, "0");
  if (secs < 60) return `${secs}s`;
  if (secs < 3600) return `${Math.floor(secs / 60)}min ${pad(secs % 60)}s`;
  return `${Math.floor(secs / 3600)}h ${pad(Math.floor((secs % 3600) / 60))}min`;
}

/** The last part of a folder path, for Windows or Unix separators. */
export function folderName(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/** Why the list can't be trusted right now, or null when the service is fine. */
export function serviceMessage(service: AiOverview["service"]): string | null {
  switch (service) {
    case "online":
      return null;
    case "offline":
      return "Serviço do focusbrew parado. Os estados voltam quando ele estiver rodando.";
    case "port_in_use":
      return "Outro programa está usando a porta do serviço do focusbrew.";
    case "unauthorized":
      return "O serviço recusou o app. Desconecte e conecte de novo em Configurações → IA.";
  }
}
