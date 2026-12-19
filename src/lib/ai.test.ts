import { afterEach, describe, expect, it, vi } from "vitest";
import {
  alertStep,
  elapsedMs,
  folderName,
  formatElapsed,
  indicatorOf,
  pendingOf,
  requestText,
  serviceMessage,
  sortSessions,
  undismissed,
} from "./ai";
import type { AiOverview, AiPending, AiSession } from "./ai";

const session = (over: Partial<AiSession> = {}): AiSession => ({
  session_id: "s1",
  name: "Exemplo",
  cwd: "C:\\exemplo\\um",
  state: "working",
  started_at: "2026-12-19T12:00:00.000Z",
  ended_at: null,
  ai_elapsed_ms: 5_000,
  last_tool: "Bash",
  ...over,
});

const pending = (id: string): AiPending => ({
  request_id: id,
  session_id: "s1",
  name: "Exemplo",
  kind: "permission",
  tool_name: "Bash",
  created_at: "2026-12-19T12:00:00.000Z",
});

const overview = (over: Partial<AiOverview> = {}): AiOverview => ({
  enabled: true,
  service: "online",
  most_urgent: "working",
  sessions: [session()],
  pending: [],
  updated_at: "2026-12-19T12:00:10.000Z",
  ...over,
});

describe("indicatorOf", () => {
  it("shows nothing with the integration off, the service away or nothing to tell", () => {
    expect(indicatorOf(null)).toBeNull();
    expect(indicatorOf(overview({ enabled: false }))).toBeNull();
    expect(indicatorOf(overview({ service: "offline" }))).toBeNull();
    expect(indicatorOf(overview({ most_urgent: null }))).toBeNull();
    expect(indicatorOf(overview({ most_urgent: "no_signal" }))).toBeNull();
    expect(indicatorOf(overview({ most_urgent: "stopped" }))).toBeNull();
  });

  it("counts the requests only while waiting for the user", () => {
    expect(indicatorOf(overview({ most_urgent: "waiting_you", pending: [pending("a"), pending("b")] }))).toEqual({
      state: "waiting_you",
      count: 2,
    });
    expect(indicatorOf(overview({ most_urgent: "error", pending: [pending("a")] }))).toEqual({ state: "error", count: 0 });
  });
});

describe("requests", () => {
  it("names the kind and the tool, never the content", () => {
    expect(requestText({ kind: "question", tool_name: "AskUserQuestion" })).toBe("fez uma pergunta");
    expect(requestText({ kind: "permission", tool_name: "Bash" })).toBe("pediu permissão para usar Bash");
    expect(requestText({ kind: "permission", tool_name: "" })).toBe("pediu permissão");
  });

  it("drops them when the service is away and keeps the order without the dismissed", () => {
    const all = [pending("a"), pending("b"), pending("c")];
    expect(pendingOf(overview({ service: "offline", pending: all }))).toEqual([]);
    expect(undismissed(pendingOf(overview({ pending: all })), new Set(["b"])).map((p) => p.request_id)).toEqual(["a", "c"]);
  });
});

describe("alertStep", () => {
  const base = { fresh: 1, autoOpen: true, visible: true, noteOpen: false, panelOpen: false };
  it("opens once from closed and holds a panel already open", () => {
    expect(alertStep(base)).toBe("open");
    expect(alertStep({ ...base, panelOpen: true })).toBe("hold");
    expect(alertStep({ ...base, fresh: 0 })).toBe("none");
  });

  it("waits for a note being written or a hidden widget, and respects the option", () => {
    expect(alertStep({ ...base, noteOpen: true })).toBe("wait");
    expect(alertStep({ ...base, noteOpen: true, panelOpen: true })).toBe("wait");
    expect(alertStep({ ...base, visible: false })).toBe("wait");
    expect(alertStep({ ...base, autoOpen: false })).toBe("seen");
  });
});

describe("list", () => {
  it("keeps counting only the working sessions since the last update", () => {
    const at = "2026-12-19T12:00:10.000Z";
    const now = Date.parse(at) + 3_000;
    expect(elapsedMs(session(), at, now)).toBe(8_000);
    expect(elapsedMs(session({ state: "waiting_you" }), at, now)).toBe(5_000);
    expect(elapsedMs(session(), at, Date.parse(at) - 3_000)).toBe(5_000);
    expect(elapsedMs(session(), "", now)).toBe(5_000);
  });

  it("puts who needs the user first, then errors, then the oldest", () => {
    const list = [
      session({ session_id: "done", state: "done" }),
      session({ session_id: "new", started_at: "2026-12-19T13:00:00.000Z" }),
      session({ session_id: "old" }),
      session({ session_id: "error", state: "error" }),
      session({ session_id: "you", state: "waiting_you" }),
    ];
    expect(sortSessions(list).map((s) => s.session_id)).toEqual(["you", "error", "old", "new", "done"]);
    expect(list[0].session_id).toBe("done");
  });

  it("formats time and folder names", () => {
    expect(formatElapsed(-5)).toBe("0s");
    expect(formatElapsed(12_900)).toBe("12s");
    expect(formatElapsed(185_000)).toBe("3min 05s");
    expect(formatElapsed(3_720_000)).toBe("1h 02min");
    expect(folderName("C:\\exemplo\\site\\")).toBe("site");
    expect(folderName("/exemplo/testes")).toBe("testes");
  });

  it("explains every service problem", () => {
    expect(serviceMessage("online")).toBeNull();
    for (const s of ["offline", "port_in_use", "unauthorized"] as const) expect(serviceMessage(s)).toBeTruthy();
  });
});

describe("sample data", () => {
  afterEach(() => {
    vi.unstubAllEnvs();
    vi.resetModules();
  });

  it("is not used without the development flag", async () => {
    vi.resetModules();
    vi.stubEnv("VITE_AI_SAMPLE", "");
    const m = await import("./aiApi");
    expect(await m.aiApi()).toBe(m.tauriAiApi);
  });

  it("is never used in a production build, even with the flag", async () => {
    vi.resetModules();
    vi.stubEnv("VITE_AI_SAMPLE", "1");
    vi.stubEnv("DEV", false);
    const m = await import("./aiApi");
    expect(await m.aiApi()).toBe(m.tauriAiApi);
  });

  it("is used in development with the flag", async () => {
    vi.resetModules();
    vi.stubEnv("VITE_AI_SAMPLE", "1");
    const m = await import("./aiApi");
    const api = await m.aiApi();
    expect(api).not.toBe(m.tauriAiApi);
    expect((await api.overview()).enabled).toBe(true);
  });
});
