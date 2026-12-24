import { useId } from 'react';
import { utcTime } from '../vocabulary/limits';
import { useRetryCooldown } from '../vocabulary/useRetryCooldown';
import { AsyncStatus } from './AsyncStatus';
import { Button } from './Button';

/**
 * The one way to offer another attempt. It waits only for a time that the server stated.
 * While it waits or works it stays focusable, so that a keyboard user keeps their place.
 */
export function RetryButton({
  subject,
  onRetry,
  working,
  retryAt,
  label = 'Try again',
}: {
  /** What the attempt is about. A page can hold several of these buttons. */
  readonly subject: string;
  readonly onRetry: () => void;
  /** The attempt that a person asked for is on its way. The owner of the attempt knows this. */
  readonly working: boolean;
  readonly retryAt?: number;
  readonly label?: string;
}) {
  const waitId = useId();
  const waiting = useRetryCooldown(retryAt);
  const held = waiting || working;

  return (
    <>
      <Button
        size="sm"
        variant="outline"
        aria-label={`${label}: ${subject}`}
        aria-describedby={waiting ? waitId : undefined}
        aria-disabled={held || undefined}
        onClick={() => {
          if (!held) onRetry();
        }}
      >
        {label}
      </Button>
      {waiting && retryAt !== undefined ? (
        <span className="sr-only" id={waitId}>
          Available after {utcTime(new Date(retryAt))}.
        </span>
      ) : null}
      <AsyncStatus as="span" live="polite" className="sr-only">
        {working ? 'In progress…' : null}
      </AsyncStatus>
    </>
  );
}
