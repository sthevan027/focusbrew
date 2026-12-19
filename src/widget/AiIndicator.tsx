import type { IndicatorState } from "../lib/ai";
import { STATE_LABEL } from "../lib/ai";
import AiGlyph from "./AiGlyph";

interface Props {
  state: IndicatorState;
  /** How many requests are waiting; shown when more than one. */
  count: number;
}

/**
 * The small tab hanging from the closed widget. It only informs: the mouse goes
 * through it (the backend's mouse zone is the widget itself).
 */
export default function AiIndicator({ state, count }: Props) {
  const label = count > 1 ? `IA: ${STATE_LABEL[state]}, ${count} pedidos` : `IA: ${STATE_LABEL[state]}`;
  return (
    <div className={`ai-indicator ${state}`} role="img" aria-label={label}>
      <AiGlyph state={state} />
      {count > 1 && <span aria-hidden="true">{count}</span>}
    </div>
  );
}
