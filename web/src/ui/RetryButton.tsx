import { useId, useState } from 'react';
import { utcTime } from '../vocabulary/limits';
import { AsyncStatus } from './AsyncStatus';
import { Button } from './Button';
import { useRetryCooldown } from './useRetryCooldown';

/**
 * The one way to offer another attempt. It waits only for a time that the server stated.
 * While it waits or works it stays focusable, so that a keyboard user keeps their place.
 */
export function RetryButton({
  subject,
  onRetry,
  retryAt,
  label = 'Try again',
}: {
  /** What the attempt is about. A page can hold several of these buttons. */
  readonly subject: string;
  /** The button is busy until the promise settles. */
  readonly onRetry: () => void | Promise<unknown>;
  readonly retryAt?: number;
  readonly label?: string;
}) {
  const waitId = useId();
  const waiting = useRetryCooldown(retryAt);
  const [busy, setBusy] = useState(false);

  const retry = async () => {
    if (waiting || busy) return;
    setBusy(true);
    try {
      await onRetry();
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <Button
        size="sm"
        variant="outline"
        aria-label={`${label}: ${subject}`}
        aria-describedby={waiting ? waitId : undefined}
        aria-disabled={waiting || busy || undefined}
        onClick={() => void retry()}
      >
        {label}
      </Button>
      {waiting && retryAt !== undefined ? (
        <span className="sr-only" id={waitId}>
          Available after {utcTime(new Date(retryAt))}.
        </span>
      ) : null}
      <AsyncStatus as="span" live="polite" className="sr-only">
        {busy ? 'In progress…' : null}
      </AsyncStatus>
    </>
  );
}
