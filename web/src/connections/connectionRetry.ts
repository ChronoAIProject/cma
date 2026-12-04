import { useMemo, useReducer } from 'react';
import { ApiError } from '@cma/client';
import { connectionClient } from './client';
import type { useConnectionWizardRead } from '../data/connections/transientRead';
import type { WizardProps } from './ConnectionWizard.types';

export const POLL_MS = 2000;
const MAX_RETRY_DELAY_MS = 2_147_483_647;

export function useConnectionRetry(
  { target, client = connectionClient, expectedOwner, forceSubscription = false }: WizardProps,
  authority?: Pick<ReturnType<typeof useConnectionWizardRead>, 'subject' | 'epoch'>,
) {
  const [, notify] = useReducer((revision: number) => revision + 1, 0);
  const key = JSON.stringify(target);
  const subject = authority?.subject;
  const epoch = authority?.epoch;
  const scope = useMemo(
    () => ({
      key,
      client,
      expectedOwner,
      forceSubscription,
      subject,
      epoch,
      retry: createConnectionRetry(notify),
    }),
    [key, client, expectedOwner, forceSubscription, subject, epoch],
  );
  return scope.retry;
}

function createConnectionRetry(notify: () => void) {
  let notBefore = 0;
  const remaining = () =>
    Math.min(MAX_RETRY_DELAY_MS, Math.max(0, Math.ceil(notBefore - performance.now())));
  return {
    remaining,
    get notBefore() {
      return notBefore;
    },
    record(cause: unknown) {
      if (!(cause instanceof ApiError) || ![429, 502, 503, 504].includes(cause.status)) return;
      const delay = cause.retryAfterMs;
      if (
        typeof delay === 'number' &&
        Number.isSafeInteger(delay) &&
        delay > 0 &&
        delay <= MAX_RETRY_DELAY_MS
      ) {
        const deadline = performance.now() + delay;
        if (deadline > notBefore) {
          notBefore = deadline;
          notify();
        }
      }
    },
    delay(failures: number) {
      const localBackoffMs = Math.min(POLL_MS * 2 ** failures, 15000);
      return Math.min(MAX_RETRY_DELAY_MS, Math.max(localBackoffMs, remaining()));
    },
  };
}
