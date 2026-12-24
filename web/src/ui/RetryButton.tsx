import { useId } from 'react';
import { utcTime } from '../vocabulary/limits';
import { useRetryCooldown } from '../vocabulary/useRetryCooldown';
import { AsyncStatus } from './AsyncStatus';
import { Button } from './Button';

/**
 * The one way to offer another attempt. It waits only for a time that the server stated.
 * While it waits or works it is held, so that a keyboard user keeps their place.
 */
export function RetryButton({
  subject,
  onRetry,
  working,
  held = false,
  retryAt,
  label = 'Try again',
}: {
  /** What the attempt is about. A page can hold several of these buttons. */
  readonly subject: string;
  readonly onRetry: () => void;
  /** The attempt that a person asked for is on its way. The owner of the attempt knows this. */
  readonly working: boolean;
  /** A press would do nothing now, for a reason that the page shows or that ends by itself. */
  readonly held?: boolean;
  readonly retryAt?: number;
  readonly label?: string;
}) {
  const waitId = useId();
  const waiting = useRetryCooldown(retryAt);

  return (
    <>
      <Button
        size="sm"
        variant="outline"
        aria-label={`${label}: ${subject}`}
        aria-describedby={waiting ? waitId : undefined}
        held={held || waiting || working}
        onClick={() => onRetry()}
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
