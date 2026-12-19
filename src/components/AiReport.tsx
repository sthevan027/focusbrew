import { useEffect, useState } from "react";
import { folderName } from "../lib/ai";
import type { AiReportData } from "../lib/ai";
import { aiApi } from "../lib/aiApi";
import { formatDuration } from "../lib/activity";

const TOP_TOOLS = 8;

interface ViewProps {
  data: AiReportData | null;
  loading: boolean;
  error: string | null;
}

/** The AI's time, apart from the user's: working counts, waiting is shown on its own. */
export function AiReportView({ data, loading, error }: ViewProps) {
  const time = (ms: number) => formatDuration(Math.round(ms / 1000));
  const waiting = data?.sessions.reduce((sum, s) => sum + s.ai_waiting_ms, 0) ?? 0;
  const errors = data?.summary.errors_count ?? 0;
  return (
    <section className="ai-report" aria-label="Tempo da IA">
      <h2>Tempo da IA</h2>
      <p className="activity-muted">Contado à parte do seu tempo. Só entra quando a IA está trabalhando.</p>

      {error && (
        <p className="activity-warning" role="status">
          Não foi possível ler o relatório da IA. Confira se o serviço do focusbrew está rodando.
        </p>
      )}
      {loading && <p className="activity-muted">Carregando…</p>}
      {!loading && !error && data && data.summary.sessions_count === 0 && (
        <p className="activity-muted">Nenhuma sessão de IA neste período.</p>
      )}

      {!loading && !error && data && data.summary.sessions_count > 0 && (
        <>
          <div className="activity-summary">
            <div>
              <span>IA trabalhando</span>
              <strong>{time(data.summary.ai_time_ms)}</strong>
            </div>
            <div>
              <span>IA esperando você</span>
              <strong>{time(waiting)}</strong>
            </div>
            <div>
              <span>{errors > 0 ? `Sessões (${errors} com erro)` : "Sessões"}</span>
              <strong>{data.summary.sessions_count}</strong>
            </div>
          </div>
          {data.by_project.length > 0 && (
            <ul className="activity-chart" aria-label="Tempo da IA por projeto">
              {data.by_project.map((p) => (
                <li key={p.cwd}>
                  <span className="activity-bar-label" title={p.cwd}>
                    {folderName(p.cwd)}
                  </span>
                  <span className="activity-bar-value">{time(p.ai_time_ms)}</span>
                </li>
              ))}
            </ul>
          )}
          {data.by_tool.length > 0 && (
            <table className="activity-table" aria-label="Ferramentas mais usadas pela IA">
              <thead>
                <tr>
                  <th>Ferramenta</th>
                  <th>Usos</th>
                  <th>Tempo</th>
                </tr>
              </thead>
              <tbody>
                {data.by_tool.slice(0, TOP_TOOLS).map((t) => (
                  <tr key={t.tool_name}>
                    <td>{t.tool_name}</td>
                    <td>{t.calls}</td>
                    <td>{time(t.ai_time_ms)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </>
      )}
    </section>
  );
}

export default function AiReport({ from, to }: { from: Date; to: Date }) {
  const [state, setState] = useState<ViewProps>({ data: null, loading: true, error: null });
  const [start, end] = [from.getTime(), to.getTime()];
  useEffect(() => {
    let gone = false;
    setState((s) => ({ ...s, loading: true }));
    aiApi()
      .then((api) => api.report(new Date(start), new Date(end)))
      .then(
        (data) => !gone && setState({ data, loading: false, error: null }),
        (e) => !gone && setState({ data: null, loading: false, error: String(e) }),
      );
    return () => {
      gone = true;
    };
  }, [start, end]);
  return <AiReportView {...state} />;
}
