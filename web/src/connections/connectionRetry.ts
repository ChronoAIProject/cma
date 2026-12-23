import { useMemo, useReducer } from 'react';
import { ApiError, MAX_RETRY_DELAY_MS, retryDelay, serverDelay } from '@cma/client';
import { connectionClient } from './client';
import type { useConnectionWizardRead } from '../data/connections/transientRead';
import type { WizardProps } from './ConnectionWizard.types';

export const POLL_MS = 2000;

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
      const delay = serverDelay(cause);
      if (delay === undefined) return;
      const deadline = performance.now() + delay;
      if (deadline > notBefore) {
        notBefore = deadline;
        notify();
      }
    },
    delay(failures: number) {
      return Math.max(retryDelay(undefined, failures + 1, 'connect'), remaining());
    },
  };
}
