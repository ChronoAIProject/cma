import { useId } from 'react';
import { Button } from '../ui/Button';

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
  const reason = stopped
    ? 'Setup stopped. Sending is unavailable. Keep this draft here or copy it to use after resolving the setup issue.'
    : (unavailableReason ?? 'Sending opens when the cloud computer is ready.');
  return (
    <div className="preparation-draft">
      <textarea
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
      <Button disabled aria-describedby={reasonId}>
        Send
      </Button>
      {draft.error ? (
        <div role="alert">
          <p>{draft.error}</p>
          {draft.retryStorage ? (
            <Button onClick={draft.retryStorage}>Retry saving draft</Button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
