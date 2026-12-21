import type { AiState } from "../lib/ai";

/**
 * One shape per state, so it never depends on color alone: three dots while
 * working, a filled circle with "!" when it needs you, an × on error, a check
 * when done, a dash for no signal or stopped.
 */
export default function AiGlyph({ state }: { state: AiState }) {
  return (
    <svg className={`ai-glyph ${state}`} width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
      {state === "working" && (
        <g fill="currentColor">
          <circle cx="2" cy="6" r="1.5" />
          <circle cx="6" cy="6" r="1.5" />
          <circle cx="10" cy="6" r="1.5" />
        </g>
      )}
      {state === "waiting_you" && (
        <>
          <circle cx="6" cy="6" r="6" fill="currentColor" />
          <path d="M6 2.8v3.8" stroke="#000" strokeWidth="1.8" strokeLinecap="round" />
          <circle cx="6" cy="9" r="1" fill="#000" />
        </>
      )}
      {state === "error" && (
        <path d="M2.5 2.5l7 7M9.5 2.5l-7 7" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" />
      )}
      {state === "done" && (
        <path d="M2 6.4l2.6 2.8L10 3" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
      )}
      {(state === "no_signal" || state === "stopped") && (
        <path d="M2.5 6h7" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
      )}
    </svg>
  );
}
