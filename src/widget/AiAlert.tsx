import type { AiPending } from "../lib/ai";
import { requestText } from "../lib/ai";
import AiGlyph from "./AiGlyph";

interface Props {
  /** Waiting requests not dismissed, oldest first. */
  requests: AiPending[];
  onDismiss: (requestId: string) => void;
  /** Absent when the AI list is already what's on screen. */
  onShowList?: () => void;
}

/**
 * "Needs you" banner. It only tells: the answer is given in the app that asked,
 * so there is no button to allow or deny, and nothing takes the focus.
 */
export default function AiAlert({ requests, onDismiss, onShowList }: Props) {
  const [first] = requests;
  if (!first) return null;
  return (
    <div className="ai-alert" role="alert">
      <AiGlyph state="waiting_you" />
      <div className="ai-alert-text">
        <strong>{first.name} precisa de você</strong>
        <span>
          {requestText(first)}. Responder no app de origem.
        </span>
      </div>
      {requests.length > 1 && <span className="ai-alert-count">1 de {requests.length}</span>}
      {onShowList && (
        <button type="button" onClick={onShowList}>
          Ver IA
        </button>
      )}
      <button type="button" aria-label={`Dispensar o aviso de ${first.name}`} onClick={() => onDismiss(first.request_id)}>
        Dispensar
      </button>
    </div>
  );
}
