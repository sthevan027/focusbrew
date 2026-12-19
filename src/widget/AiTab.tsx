import { STATE_LABEL, elapsedMs, formatElapsed, serviceMessage, sortSessions } from "../lib/ai";
import type { AiOverview } from "../lib/ai";
import AiGlyph from "./AiGlyph";
import { useNow } from "./hooks";

/** The panel's "IA" tab: who is working, waiting, done or broken. */
export default function AiTab({ overview }: { overview: AiOverview | null }) {
  const running = overview?.sessions.some((s) => s.state === "working") ?? false;
  const now = useNow(running, 0);

  if (!overview) return <p className="ai-empty">Carregando…</p>;
  const problem = serviceMessage(overview.service);
  if (problem) {
    return (
      <p className="ai-empty ai-problem" role="status">
        {problem}
      </p>
    );
  }
  if (overview.sessions.length === 0) {
    return <p className="ai-empty">Nenhuma sessão agora. Só agentes que usam Claude aparecem aqui.</p>;
  }
  return (
    // Focusable so the keyboard can scroll a long list.
    <ul className="ai-list" aria-label="Sessões de IA" tabIndex={0}>
      {sortSessions(overview.sessions).map((s) => (
        <li key={s.session_id} className={`ai-row ${s.state}`}>
          <AiGlyph state={s.state} />
          <span className="ai-name" title={s.name}>
            {s.name}
          </span>
          <span className="ai-state">{STATE_LABEL[s.state]}</span>
          <span className="ai-time">{formatElapsed(elapsedMs(s, overview.updated_at, now))}</span>
          <span className="ai-tool">{s.last_tool ?? "—"}</span>
        </li>
      ))}
    </ul>
  );
}
