// The AI commands of the backend. In development, `VITE_AI_SAMPLE=1` swaps them
// for sample data; a production build never contains that module.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AiConnectPreview, AiIntegrationStatus, AiOverview, AiReportData, AiTarget } from "./ai";

export interface AiApi {
  overview: () => Promise<AiOverview>;
  /** Calls `cb` on every change; resolves to the function that stops it. */
  subscribe: (cb: (overview: AiOverview) => void) => Promise<() => void>;
  status: () => Promise<AiIntegrationStatus>;
  /** Writes nothing. */
  preview: (target: AiTarget) => Promise<AiConnectPreview>;
  connect: (target: AiTarget, label: string | null) => Promise<AiIntegrationStatus>;
  disconnect: (target: AiTarget) => Promise<AiIntegrationStatus>;
  report: (from: Date, to: Date) => Promise<AiReportData>;
}

export const tauriAiApi: AiApi = {
  overview: () => invoke<AiOverview>("get_ai_overview"),
  subscribe: (cb) => listen<AiOverview>("ai-overview-changed", (event) => cb(event.payload)),
  status: () => invoke<AiIntegrationStatus>("ai_integration_status"),
  preview: (target) => invoke<AiConnectPreview>("ai_preview_connect", { target }),
  connect: (target, label) => invoke<AiIntegrationStatus>("ai_connect", { target, label }),
  disconnect: (target) => invoke<AiIntegrationStatus>("ai_disconnect", { target }),
  report: (from, to) => invoke<AiReportData>("get_ai_report", { from: from.toISOString(), to: to.toISOString() }),
};

let loaded: Promise<AiApi> | null = null;

export function aiApi(): Promise<AiApi> {
  loaded ??=
    import.meta.env.DEV && import.meta.env.VITE_AI_SAMPLE === "1"
      ? import("./aiSample").then((m) => m.sampleAiApi())
      : Promise.resolve(tauriAiApi);
  return loaded;
}
