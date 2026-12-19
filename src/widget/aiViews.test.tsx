import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { AiReportView } from "../components/AiReport";
import type { AiOverview, AiPending, AiReportData } from "../lib/ai";
import type { AppConfig } from "../lib/types";
import { AiSectionView } from "../settings/AiSection";
import AiAlert from "./AiAlert";
import AiIndicator from "./AiIndicator";
import AiTab from "./AiTab";

const noop = () => {};

const pending = (id: string, name: string): AiPending => ({
  request_id: id,
  session_id: id,
  name,
  kind: "permission",
  tool_name: "Bash",
  created_at: "2026-12-19T12:00:00.000Z",
});

const overview: AiOverview = {
  enabled: true,
  service: "online",
  most_urgent: "waiting_you",
  sessions: [
    {
      session_id: "a",
      name: "Site de teste",
      cwd: "C:\\exemplo\\site",
      state: "done",
      started_at: "2026-12-19T12:00:00.000Z",
      ended_at: null,
      ai_elapsed_ms: 65_000,
      last_tool: null,
    },
    {
      session_id: "b",
      name: "Revisão",
      cwd: "C:\\exemplo\\revisao",
      state: "waiting_you",
      started_at: "2026-12-19T12:01:00.000Z",
      ended_at: null,
      ai_elapsed_ms: 1_000,
      last_tool: "Bash",
    },
  ],
  pending: [],
  updated_at: "2026-12-19T12:02:00.000Z",
};

describe("indicator", () => {
  it("says the state in words for screen readers and shows a count over one", () => {
    const html = renderToStaticMarkup(<AiIndicator state="waiting_you" count={2} />);
    expect(html).toContain('aria-label="IA: Esperando você, 2 pedidos"');
    expect(html).toContain(">2<");
    expect(renderToStaticMarkup(<AiIndicator state="working" count={0} />)).toContain('aria-label="IA: Trabalhando"');
  });

  it("draws a different shape for each state, not only a color", () => {
    const shapes = (["working", "waiting_you", "error", "done"] as const).map((state) =>
      renderToStaticMarkup(<AiIndicator state={state} count={0} />).replace(/^.*?<svg[^>]*>|<\/svg>.*$/g, ""),
    );
    expect(new Set(shapes).size).toBe(4);
  });
});

describe("alert", () => {
  it("shows the oldest request with the queue, and no way to answer or take focus", () => {
    const html = renderToStaticMarkup(
      <AiAlert requests={[pending("1", "Revisão"), pending("2", "Testes")]} onDismiss={noop} onShowList={noop} />,
    );
    expect(html).toContain('role="alert"');
    expect(html).toContain("Revisão precisa de você");
    expect(html).toContain("pediu permissão para usar Bash. Responder no app de origem.");
    expect(html).toContain("1 de 2");
    expect(html).not.toContain("Testes");
    expect(html).not.toMatch(/autofocus/i);
    expect([...html.matchAll(/<button[^>]*>(.*?)<\/button>/g)].map((m) => m[1])).toEqual(["Ver IA", "Dispensar"]);
  });

  it("is absent without requests", () => {
    expect(renderToStaticMarkup(<AiAlert requests={[]} onDismiss={noop} />)).toBe("");
  });
});

describe("IA list", () => {
  it("lists name, state in words, time and last tool, the waiting one first", () => {
    const html = renderToStaticMarkup(<AiTab overview={overview} />);
    expect(html.indexOf("Revisão")).toBeLessThan(html.indexOf("Site de teste"));
    expect(html).toContain("Esperando você");
    expect(html).toContain("1min 05s");
    expect(html).toContain('<span class="ai-tool">—</span>');
  });

  it("has loading, empty and service states", () => {
    expect(renderToStaticMarkup(<AiTab overview={null} />)).toContain("Carregando");
    expect(renderToStaticMarkup(<AiTab overview={{ ...overview, sessions: [] }} />)).toContain("Nenhuma sessão agora");
    expect(renderToStaticMarkup(<AiTab overview={{ ...overview, service: "offline" }} />)).toContain("Serviço do focusbrew parado");
  });
});

describe("Settings → IA", () => {
  const view = (over: Partial<Parameters<typeof AiSectionView>[0]> = {}) =>
    renderToStaticMarkup(
      <AiSectionView
        config={{} as AppConfig}
        set={noop}
        status={{ targets: [] }}
        loadError={null}
        overview={null}
        draft={null}
        error={null}
        busy={false}
        onRetry={noop}
        onPreview={noop}
        onConfirm={noop}
        onCancel={noop}
        onDisconnect={noop}
        {...over}
      />,
    );

  it("starts disconnected, with the notices locked and only Claude explained", () => {
    const html = view();
    expect(html).toContain('aria-label="Conectar Claude Code"');
    expect(html).not.toContain("Desconectar");
    expect(html).toContain("Só agentes que usam Claude");
    expect(html.match(/role="switch"[^>]*disabled=""|disabled=""[^>]*role="switch"/g)).toHaveLength(3);
  });

  it("offers repair and disconnect, and names each folder", () => {
    const html = view({
      status: {
        targets: [
          { target: { kind: "claude_user" }, label: null, status: "needs_repair" },
          { target: { kind: "folder", path: "C:\\exemplo\\revisao" }, label: null, status: "connected" },
        ],
      },
    });
    expect(html).toContain('aria-label="Reparar Claude Code"');
    expect(html).toContain('aria-label="Desconectar Claude Code"');
    expect(html).toContain('aria-label="Desconectar revisao"');
    expect(html).not.toContain('role="switch" aria-checked="true" disabled');
  });

  it("previews the change before confirming", () => {
    const html = view({
      draft: {
        target: { kind: "claude_user" },
        label: null,
        preview: {
          file: "C:\\exemplo\\settings.json",
          creates_file: true,
          events: ["Stop", "Notification"],
          backup_file: null,
          warnings: ["Aviso de exemplo"],
        },
      },
    });
    expect(html).toContain("(será criado)");
    expect(html).toContain("Stop, Notification");
    expect(html).toContain("Aviso de exemplo");
    expect(html).toContain("Confirmar e conectar");
    expect(html).toContain("Cancelar");
  });

  it("has loading and error states", () => {
    expect(view({ status: null })).toContain("Carregando");
    expect(view({ status: null, loadError: "falhou" })).toContain("Tentar de novo");
    expect(view({ error: "não deu" })).toContain('role="alert"');
  });
});

describe("AI report", () => {
  const data: AiReportData = {
    period: { from: "", to: "" },
    summary: { ai_time_ms: 3_720_000, sessions_count: 2, errors_count: 1 },
    by_project: [{ cwd: "C:\\exemplo\\site", ai_time_ms: 3_720_000, sessions: 2, errors: 1 }],
    by_tool: [{ tool_name: "Bash", calls: 4, ai_time_ms: 120_000 }],
    sessions: [
      { session_id: "a", cwd: "", started_at: "", ended_at: "", ai_elapsed_ms: 0, ai_waiting_ms: 180_000, state: "done" },
    ],
  };

  it("keeps the AI time in its own block, working apart from waiting", () => {
    const html = renderToStaticMarkup(<AiReportView data={data} loading={false} error={null} />);
    expect(html).toContain("Tempo da IA");
    expect(html).toContain("<span>IA trabalhando</span><strong>1h 2min</strong>");
    expect(html).toContain("<span>IA esperando você</span><strong>3min</strong>");
    expect(html).toContain("Sessões (1 com erro)");
    expect(html).toContain(">site</span>");
    expect(html).toContain("<td>Bash</td>");
  });

  it("has loading, empty and error states", () => {
    const empty = { ...data, summary: { ai_time_ms: 0, sessions_count: 0, errors_count: 0 } };
    expect(renderToStaticMarkup(<AiReportView data={null} loading error={null} />)).toContain("Carregando");
    expect(renderToStaticMarkup(<AiReportView data={empty} loading={false} error={null} />)).toContain("Nenhuma sessão de IA");
    expect(renderToStaticMarkup(<AiReportView data={null} loading={false} error="x" />)).toContain('role="status"');
  });
});
