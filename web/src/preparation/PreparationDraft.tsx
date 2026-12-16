import { useId, useRef, type Ref } from 'react';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { useAutosizeTextarea } from '../ui/useAutosizeTextarea';
import sizing from '../ui/AutosizeTextarea.module.css';
import styles from './PreparationFrame.module.css';

export interface PreparationDraftValue {
  readonly text: string;
  readonly change: (text: string) => void;
  readonly error?: string;
  readonly retryStorage?: () => void;
}

export function PreparationDraft({
  draft,
  stopped = false,
  framed = false,
  boxRef,
  unavailableReason,
}: {
  readonly draft: PreparationDraftValue;
  readonly stopped?: boolean;
  readonly framed?: boolean;
  readonly boxRef?: Ref<HTMLDivElement>;
  readonly unavailableReason?: string;
}) {
  const reasonId = useId();
  const input = useRef<HTMLTextAreaElement>(null);
  useAutosizeTextarea(input, draft.text);
  const reason = stopped
    ? 'Setup stopped. Sending is unavailable. Keep this draft here or copy it to use after resolving the setup issue.'
    : (unavailableReason ?? 'Sending opens when the cloud computer is ready.');
  return (
    <div
      ref={boxRef}
      className={framed ? `preparation-draft ${styles.draft}` : 'preparation-draft'}
      data-preparation-composer={framed ? '' : undefined}
    >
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
      <div
        className={
          framed ? `preparation-draft__actions ${styles.actions}` : 'preparation-draft__actions'
        }
      >
        <Button variant="primary" size="sm" disabled aria-describedby={reasonId}>
          Send
        </Button>
      </div>
      {draft.error ? (
        <div className={framed ? styles.draftError : undefined}>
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
        </div>
      ) : null}
    </div>
  );
}
