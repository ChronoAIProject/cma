import { useId, useRef } from 'react';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { useAutosizeTextarea } from '../ui/useAutosizeTextarea';
import sizing from '../ui/AutosizeTextarea.module.css';

export interface PreparationDraftValue {
  readonly text: string;
  readonly change: (text: string) => void;
  readonly error?: string;
  readonly retryStorage?: () => void;
}

export function PreparationDraft({
  draft,
  stopped = false,
  unavailableReason,
}: {
  readonly draft: PreparationDraftValue;
  readonly stopped?: boolean;
  readonly unavailableReason?: string;
}) {
  const reasonId = useId();
  const input = useRef<HTMLTextAreaElement>(null);
  useAutosizeTextarea(input, draft.text);
  const reason = stopped
    ? 'Setup stopped. Sending is unavailable. Keep this draft here or copy it to use after resolving the setup issue.'
    : (unavailableReason ?? 'Sending opens when the cloud computer is ready.');
  return (
    <div className="preparation-draft">
      <textarea
        className={sizing.field}
        ref={input}
        aria-label="Follow-up message"
        aria-describedby={reasonId}
        value={draft.text}
        onChange={(event) => draft.change(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) event.preventDefault();
        }}
        placeholder={
          stopped ? 'Keep or copy your draft' : 'Keep a follow-up here while setup finishes'
        }
      />
      <p id={reasonId}>{reason}</p>
      <div className="preparation-draft__actions">
        <Button variant="primary" size="sm" disabled aria-describedby={reasonId}>
          Send
        </Button>
      </div>
      {draft.error ? (
        <Alert
          tone="error"
          actions={
            draft.retryStorage ? (
              <Button variant="outline" size="sm" onClick={draft.retryStorage}>
                Retry saving draft
              </Button>
            ) : undefined
          }
        >
          {draft.error}
        </Alert>
      ) : null}
    </div>
  );
}
