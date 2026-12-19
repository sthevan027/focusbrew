import { useEffect, useRef, useState } from "react";
import type { MutableRefObject } from "react";
import { alertStep, pendingOf, undismissed } from "../lib/ai";
import type { AiOverview, AiPending } from "../lib/ai";

interface Options {
  overview: AiOverview | null;
  /** True while a request keeps the panel open; the widget also clears it when the panel closes. */
  held: MutableRefObject<boolean>;
  autoOpen: boolean;
  visible: boolean;
  noteOpen: boolean;
  panelOpen: boolean;
  /** Open the panel from closed. */
  onOpen: () => void;
  /** Keep the already open panel from closing. */
  onHold: () => void;
  /** Nothing is waiting anymore. `close`: the panel only opened for this and the user dismissed it. */
  onRelease: (close: boolean) => void;
}

/** Which requests are on screen, and when the widget opens or lets go for them. */
export function useAiAlerts(options: Options): { alerts: AiPending[]; dismiss: (requestId: string) => void } {
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(() => new Set());
  const pending = pendingOf(options.overview);
  const alerts = undismissed(pending, dismissed);
  // Each request opens the widget once, even after it was closed by hand.
  const announced = useRef(new Set<string>());
  const opened = useRef(false);
  const latest = useRef(options);
  latest.current = options;

  const ids = alerts.map((a) => a.request_id).join("\n");
  useEffect(() => {
    const { held, autoOpen, visible, noteOpen, panelOpen, onOpen, onHold, onRelease } = latest.current;
    const fresh = alerts.filter((a) => !announced.current.has(a.request_id));
    const step = alertStep({ fresh: fresh.length, autoOpen, visible, noteOpen, panelOpen });
    if (step !== "none" && step !== "wait") for (const a of fresh) announced.current.add(a.request_id);
    if (step === "open") {
      held.current = true;
      opened.current = true;
      onOpen();
    } else if (step === "hold") {
      // A panel already held for an earlier request keeps how it was opened.
      if (!held.current) opened.current = false;
      held.current = true;
      onHold();
    } else if (alerts.length === 0 && held.current) {
      held.current = false;
      onRelease(false);
    }
    // `alerts` follows `ids`; the callbacks are read from the ref.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ids, options.autoOpen, options.visible, options.noteOpen]);

  const dismiss = (requestId: string) => {
    const next = new Set(dismissed).add(requestId);
    setDismissed(next);
    const { held, onRelease } = latest.current;
    if (held.current && undismissed(pending, next).length === 0) {
      held.current = false;
      onRelease(opened.current);
    }
  };

  return { alerts, dismiss };
}
