import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useRef } from 'react';
import type { ResourceViewsClient } from './client';
import type { RevocationIntent } from './revocationIntent';
import type { RetainedShareChange } from './retainedShareChange';
import { usePendingRevocationQuery } from '../data/revocations';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';

export function RevocationStatus({
  client,
  owner,
  target,
  expected,
  intent,
  onEffective,
}: {
  readonly client: ResourceViewsClient;
  readonly owner: string | undefined;
  readonly target: { readonly kind: 'agent' | 'sandbox'; readonly id: string };
  readonly expected?: RetainedShareChange;
  readonly intent: RevocationIntent;
  readonly onEffective: (shareId: string, unresolved: number) => void;
}) {
  const { result, failed, retry } = usePendingRevocationQuery(
    client,
    owner,
    target,
    intent,
    expected,
  );
  const completed = useRef<typeof result>(undefined);
  const status = result?.status;
  const error = failed
    ? 'Revocation could not be confirmed. Your original request is saved.'
    : result?.retained === false
      ? 'The access change is confirmed, but saved recovery information could not be updated. Keep this tab open and restore session storage.'
      : undefined;
  useEffect(() => {
    if (result?.retained && status?.state === 'effective' && completed.current !== result) {
      completed.current = result;
      onEffective(intent.shareId, status.unresolved_effects);
    }
  }, [result, status, intent.shareId, onEffective]);
  return (
    <div aria-label="Revocation status">
      <AsyncStatus as="p" live="polite">
        {status?.state === 'effective'
          ? expected?.revoked === false
            ? 'Access change confirmed.'
            : 'Access revoked.'
          : status?.deadline_exceeded
            ? expected?.revoked === false
              ? 'The access change is taking longer than expected. It has not been confirmed.'
              : 'Revocation is taking longer than expected. Access removal has not been confirmed.'
            : status?.state === 'evidence_received'
              ? expected?.revoked === false
                ? 'Work has stopped. Confirming the access change…'
                : 'Work has stopped. Confirming access removal…'
              : expected?.revoked === false
                ? 'Access change pending. Waiting for in-flight work to stop.'
                : 'Revocation pending. Waiting for in-flight work to stop.'}
      </AsyncStatus>
      {status === undefined || status.unresolved_effects > 0 ? (
        <p>Previously submitted external requests may still complete.</p>
      ) : null}
      {error ? (
        <Alert
          tone="error"
          actions={
            <Button
              variant="outline"
              size="sm"
              onClick={() => void retry({ cancelRefetch: false })}
            >
              Check revocation
            </Button>
          }
        >
          {error}
        </Alert>
      ) : null}
    </div>
  );
}
