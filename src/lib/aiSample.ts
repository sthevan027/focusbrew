// Sample data for development only (`VITE_AI_SAMPLE=1 bun run tauri dev`), loaded
// by aiApi.ts behind `import.meta.env.DEV`. Every name and path here is made up.
import type { AiApi } from "./aiApi";
import type { AiIntegrationStatus, AiOverview, AiReportData, AiSession, AiTarget } from "./ai";
import { folderName } from "./ai";

/** How long after opening the first request shows up, so there is time to start typing elsewhere. */
export const SAMPLE_REQUEST_AFTER_MS = 12_000;

const at = (ms: number) => new Date(ms).toISOString();

const session = (id: string, name: string, state: AiSession["state"], now: number, over: Partial<AiSession> = {}): AiSession => ({
  session_id: id,
  name,
  cwd: `C:\\exemplo\\${id}`,
  state,
  started_at: at(now - 600_000),
  ended_at: state === "done" || state === "error" ? at(now - 30_000) : null,
  ai_elapsed_ms: 95_000,
  last_tool: "Edit",
  ...over,
});

/** `waiting` adds a permission request and a question to the queue. */
export function sampleOverview(now: number, waiting: boolean): AiOverview {
  return {
    enabled: true,
    service: "online",
    most_urgent: waiting ? "waiting_you" : "error",
    sessions: [
      session("site", "Site de exemplo", waiting ? "waiting_you" : "working", now, { last_tool: "Bash" }),
      session("revisao", "Agente de revisão", waiting ? "waiting_you" : "working", now, { last_tool: "Read" }),
      session("testes", "Testes", "error", now, { last_tool: "Bash", ai_elapsed_ms: 42_000 }),
      session("docs", "Documentação", "done", now, { ai_elapsed_ms: 3_725_000 }),
    ],
    pending: waiting
      ? [
          { request_id: "r1", session_id: "site", name: "Site de exemplo", kind: "permission", tool_name: "Bash", created_at: at(now - 2_000) },
          { request_id: "r2", session_id: "revisao", name: "Agente de revisão", kind: "question", tool_name: "AskUserQuestion", created_at: at(now - 1_000) },
        ]
      : [],
    updated_at: at(now),
  };
}

export const sampleReport = (from: Date, to: Date): AiReportData => ({
  period: { from: from.toISOString(), to: to.toISOString() },
  summary: { ai_time_ms: 4_320_000, sessions_count: 4, errors_count: 1 },
  by_project: [
    { cwd: "C:\\exemplo\\site", ai_time_ms: 2_700_000, sessions: 2, errors: 0 },
    { cwd: "C:\\exemplo\\testes", ai_time_ms: 1_620_000, sessions: 2, errors: 1 },
  ],
  by_tool: [
    { tool_name: "Bash", calls: 31, ai_time_ms: 1_500_000 },
    { tool_name: "Edit", calls: 18, ai_time_ms: 600_000 },
  ],
  sessions: [
    {
      session_id: "site",
      cwd: "C:\\exemplo\\site",
      started_at: from.toISOString(),
      ended_at: "",
      ai_elapsed_ms: 2_700_000,
      ai_waiting_ms: 540_000,
      state: "working",
    },
  ],
});

const same = (a: AiTarget, b: AiTarget) =>
  a.kind === b.kind && (a.kind !== "folder" || b.kind !== "folder" || a.path === b.path);

export function sampleAiApi(): AiApi {
  const startedAt = Date.now();
  const current = () => sampleOverview(startedAt, Date.now() - startedAt >= SAMPLE_REQUEST_AFTER_MS);
  let status: AiIntegrationStatus = {
    targets: [{ target: { kind: "claude_user" }, label: null, status: "connected" }],
  };
  const without = (target: AiTarget) => status.targets.filter((t) => !same(t.target, target));
  return {
    overview: async () => current(),
    subscribe: async (cb) => {
      const id = window.setTimeout(() => cb(current()), SAMPLE_REQUEST_AFTER_MS + 50);
      return () => window.clearTimeout(id);
    },
    status: async () => status,
    preview: async (target) => ({
      file: target.kind === "folder" ? `${target.path}\\.claude\\settings.local.json` : "C:\\exemplo\\.claude\\settings.json",
      creates_file: target.kind === "folder",
      events: ["SessionStart", "UserPromptSubmit", "PreToolUse", "PermissionRequest", "Stop"],
      backup_file: target.kind === "folder" ? null : "C:\\exemplo\\.claude\\settings.json.focusbrew-backup",
      warnings: [],
    }),
    connect: async (target, label) => {
      const name = label ?? (target.kind === "folder" ? folderName(target.path) : null);
      status = { targets: [...without(target), { target, label: name, status: "connected" }] };
      return status;
    },
    disconnect: async (target) => {
      status = { targets: without(target) };
      return status;
    },
    report: async (from, to) => sampleReport(from, to),
  };
}
