import { useCallback, useEffect, useRef, useState } from "react";
import AiReport from "../components/AiReport";
import { folderName, serviceMessage } from "../lib/ai";
import type { AiConnectPreview, AiIntegrationStatus, AiIntegrationTarget, AiOverview, AiTarget } from "../lib/ai";
import { aiApi } from "../lib/aiApi";
import type { AiApi } from "../lib/aiApi";
import { periodRange } from "../lib/activityReport";
import type { Period } from "../lib/activityReport";
import { useAiOverview } from "../lib/useAiOverview";
import type { AppConfig } from "../lib/types";
import Row from "./Row";
import type { SectionProps } from "./Row";
import Switch from "./Switch";

const STATUS_LABEL: Record<AiIntegrationTarget["status"], string> = {
  connected: "Conectado",
  disconnected: "Desconectado",
  needs_repair: "Precisa de reparo",
};

export interface AiDraft {
  target: AiTarget;
  label: string | null;
  preview: AiConnectPreview;
}

interface ViewProps {
  config: AppConfig;
  set: SectionProps["set"];
  /** Null while loading or after `loadError`. */
  status: AiIntegrationStatus | null;
  loadError: string | null;
  overview: AiOverview | null;
  /** The connection being confirmed. */
  draft: AiDraft | null;
  error: string | null;
  busy: boolean;
  onRetry: () => void;
  onPreview: (target: AiTarget, label: string | null) => void;
  onConfirm: () => void;
  onCancel: () => void;
  onDisconnect: (target: AiTarget) => void;
}

const CLAUDE_USER: AiTarget = { kind: "claude_user" };

const targetKey = (t: AiTarget) => (t.kind === "folder" ? t.path : t.kind);

export function AiSectionView(props: ViewProps) {
  const { config, set, status, loadError, overview, draft, error, busy } = props;
  const [path, setPath] = useState("");
  const [name, setName] = useState("");
  // The preview sits below the list; bring it into view from whichever button asked for it.
  const previewRef = useRef<HTMLElement>(null);
  useEffect(() => {
    previewRef.current?.scrollIntoView({ block: "nearest" });
  }, [draft]);

  const user = status?.targets.find((t) => t.target.kind === "claude_user") ?? {
    target: CLAUDE_USER,
    label: null,
    status: "disconnected" as const,
  };
  const folders = status?.targets.filter((t) => t.target.kind === "folder") ?? [];
  const connected = status?.targets.some((t) => t.status !== "disconnected") ?? false;
  const problem = connected && overview ? serviceMessage(overview.service) : null;

  const controls = (t: AiIntegrationTarget, title: string) => (
    <div className="ai-actions">
      <span className={`ai-status ${t.status}`}>{STATUS_LABEL[t.status]}</span>
      {t.status !== "connected" && (
        <button
          type="button"
          className="update-button"
          disabled={busy}
          aria-label={`${t.status === "needs_repair" ? "Reparar" : "Conectar"} ${title}`}
          onClick={() => props.onPreview(t.target, t.label)}
        >
          {t.status === "needs_repair" ? "Reparar" : "Conectar"}
        </button>
      )}
      {t.status !== "disconnected" && (
        <button
          type="button"
          className="update-button"
          disabled={busy}
          aria-label={`Desconectar ${title}`}
          onClick={() => props.onDisconnect(t.target)}
        >
          Desconectar
        </button>
      )}
    </div>
  );

  return (
    <div className="ai-settings">
      <p className="row-hint">
        O widget mostra quando a IA está trabalhando e avisa quando ela precisa de você. Só agentes que usam Claude
        aparecem. Suas perguntas, comandos e respostas não são guardados.
      </p>

      {loadError ? (
        <div className="group">
          <Row title="Não foi possível ler a integração" hint={loadError}>
            <button type="button" className="update-button" onClick={props.onRetry}>
              Tentar de novo
            </button>
          </Row>
        </div>
      ) : !status ? (
        <p className="empty" role="status">
          Carregando…
        </p>
      ) : (
        <>
          {problem && (
            <p className="error" role="status">
              {problem}
            </p>
          )}
          <div className="group">
            <Row title="Claude Code" hint="Todas as suas sessões neste computador">
              {controls(user, "Claude Code")}
            </Row>
            {folders.map((t) => {
              const folder = t.target.kind === "folder" ? t.target.path : "";
              const title = t.label ?? folderName(folder);
              return (
                <Row key={targetKey(t.target)} title={title} hint={folder}>
                  {controls(t, title)}
                </Row>
              );
            })}
          </div>

          <form
            className="group"
            onSubmit={(e) => {
              e.preventDefault();
              if (path.trim()) props.onPreview({ kind: "folder", path: path.trim() }, name.trim() || null);
            }}
          >
            <Row title="Conectar pasta de agente" hint="O caminho completo da pasta e um nome para aparecer no widget">
              <div className="ai-folder">
                <input
                  className="select"
                  aria-label="Caminho da pasta"
                  placeholder="C:\caminho\da\pasta"
                  value={path}
                  onChange={(e) => setPath(e.target.value)}
                />
                <input
                  className="select"
                  aria-label="Nome do agente"
                  placeholder="Nome"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                />
                <button type="submit" className="update-button" disabled={busy || !path.trim()}>
                  Ver o que muda
                </button>
              </div>
            </Row>
          </form>
        </>
      )}

      {draft && (
        <section ref={previewRef} className="group ai-preview" aria-label="O que vai mudar">
          <strong>Antes de conectar, veja o que muda</strong>
          <dl>
            <dt>Arquivo</dt>
            <dd>
              {draft.preview.file}
              {draft.preview.creates_file && " (será criado)"}
            </dd>
            <dt>Cópia de segurança</dt>
            <dd>{draft.preview.backup_file ?? "Não é preciso, o arquivo ainda não existe"}</dd>
            <dt>O que entra</dt>
            <dd>Só os avisos do focusbrew para: {draft.preview.events.join(", ")}</dd>
          </dl>
          {draft.preview.warnings.map((w) => (
            <p key={w} className="error">
              {w}
            </p>
          ))}
          <div className="ai-actions">
            <button type="button" className="update-button available" disabled={busy} onClick={props.onConfirm}>
              Confirmar e conectar
            </button>
            <button type="button" className="update-button" disabled={busy} onClick={props.onCancel}>
              Cancelar
            </button>
          </div>
        </section>
      )}

      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}

      <div className="group">
        <Row title="Abrir o widget sozinho" hint="Quando a IA precisar de você. Não tira o foco do que você está digitando">
          <Switch
            label="Abrir o widget sozinho"
            disabled={!connected}
            checked={config.ai_auto_open ?? true}
            onChange={(v) => set({ ai_auto_open: v })}
          />
        </Row>
        <Row title="Avisar quando precisar de você" hint="Notificação do Windows, só com o nome e o tipo do pedido">
          <Switch
            label="Avisar quando precisar de você"
            disabled={!connected}
            checked={config.ai_notify_needs_you ?? true}
            onChange={(v) => set({ ai_notify_needs_you: v })}
          />
        </Row>
        <Row title="Avisar quando terminar" hint="Notificação do Windows quando uma sessão acaba">
          <Switch
            label="Avisar quando terminar"
            disabled={!connected}
            checked={config.ai_notify_done ?? true}
            onChange={(v) => set({ ai_notify_done: v })}
          />
        </Row>
      </div>
    </div>
  );
}

const PERIODS: { id: Period; label: string }[] = [
  { id: "today", label: "Hoje" },
  { id: "week", label: "Esta semana" },
  { id: "month", label: "Este mês" },
];

/** The AI report also lives here: "Atividade" only exists with activity tracking on. */
function AiReportWithPeriod() {
  const [period, setPeriod] = useState<Period>("today");
  const { from, to } = periodRange(period, new Date());
  return (
    <>
      <div className="activity-periods" role="tablist" aria-label="Período do relatório da IA">
        {PERIODS.map((p) => (
          <button
            key={p.id}
            type="button"
            role="tab"
            aria-selected={period === p.id}
            className={period === p.id ? "active" : ""}
            onClick={() => setPeriod(p.id)}
          >
            {p.label}
          </button>
        ))}
      </div>
      <AiReport from={from} to={to} />
    </>
  );
}

export default function AiSection({ config, set }: SectionProps) {
  const overview = useAiOverview();
  const [status, setStatus] = useState<AiIntegrationStatus | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [draft, setDraft] = useState<AiDraft | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(() => {
    setLoadError(null);
    aiApi()
      .then((api) => api.status())
      .then(setStatus, (e) => setLoadError(String(e)));
  }, []);
  useEffect(load, [load]);

  const run = async (action: (api: AiApi) => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await action(await aiApi());
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <AiSectionView
        config={config}
        set={set}
        status={status}
        loadError={loadError}
        overview={overview}
        draft={draft}
        error={error}
        busy={busy}
        onRetry={load}
        onPreview={(target, label) =>
          run(async (api) => setDraft({ target, label, preview: await api.preview(target) }))
        }
        onCancel={() => setDraft(null)}
        onConfirm={() =>
          draft &&
          run(async (api) => {
            setStatus(await api.connect(draft.target, draft.label));
            setDraft(null);
          })
        }
        onDisconnect={(target) =>
          run(async (api) => {
            setDraft(null);
            setStatus(await api.disconnect(target));
          })
        }
      />
      {status?.targets.some((t) => t.status === "connected") && <AiReportWithPeriod />}
    </>
  );
}
