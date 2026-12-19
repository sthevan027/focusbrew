import { useEffect, useState } from "react";
import type { AiOverview } from "./ai";
import { aiApi } from "./aiApi";

/**
 * The latest overview, or null while unknown. Listens first, then asks once; a
 * backend without the AI commands leaves it null and nothing changes on screen.
 */
export function useAiOverview(): AiOverview | null {
  const [overview, setOverview] = useState<AiOverview | null>(null);
  useEffect(() => {
    let gone = false;
    let heard = false;
    let stop: (() => void) | undefined;
    const start = async () => {
      const api = await aiApi();
      stop = await api.subscribe((next) => {
        heard = true;
        if (!gone) setOverview(next);
      });
      if (gone) return stop();
      const first = await api.overview();
      // An event that arrived meanwhile is newer than this answer.
      if (!gone && !heard) setOverview(first);
    };
    start().catch((err) => console.warn("focusbrew:", err));
    return () => {
      gone = true;
      stop?.();
    };
  }, []);
  return overview;
}
