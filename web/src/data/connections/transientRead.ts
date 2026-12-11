import { type ConnectionClient, type ConnectionReport } from '../../connections/client';
import { POLL_MS, type useConnectionRetry } from '../../connections/connectionRetry';
import { watchRecovery, type ReadIdentity } from '../readScheduler';
import type { ReadRuntime } from '../readRuntime';
import {
  focusManager,
  isCancelledError,
  useQueryClient,
  type QueryClient,
} from '@tanstack/react-query';
import { useCallback } from 'react';
import { authorityQueryKey } from '../authorityQueryKey';
import { useBootstrapRead } from '../bootstrapRead';
import { useResourceAuthority, useResourceQueryClient } from '../resourceQuery';

let nextRead = 0;

interface ConnectionReadScope {
  readonly owner: string | undefined;
  readonly epoch: number;
  readonly signal?: AbortSignal;
}

const cancelledError = () => new DOMException('Connection check cancelled.', 'AbortError');

export function useConnectionRead() {
  const client = useQueryClient(useResourceQueryClient());
  const { subject, epoch, session, enabled } = useResourceAuthority();
  const start = useCallback(
    <Value>(owner: string | undefined, read: (signal: AbortSignal) => Promise<Value>) => {
      if (!enabled || session?.aborted || (subject && owner && subject !== owner))
        return { result: Promise.reject<Value>(cancelledError()), cancelled: true, cancel() {} };
      return startConnectionRead(client, read, { owner: subject ?? owner, epoch, signal: session });
    },
    [client, enabled, epoch, session, subject],
  );
  return { start, subject, epoch, enabled };
}

export function useConnectionWizardRead(publicLaunch: boolean, owner?: string) {
  const { start, subject, epoch, enabled } = useConnectionRead();
  const bootstrap = useBootstrapRead();
  const useBootstrap = publicLaunch && subject === undefined && owner === undefined;
  const canRead = enabled && (subject === undefined || owner === undefined || subject === owner);
  return {
    subject,
    epoch,
    read: <Value>(read: (signal: AbortSignal) => Promise<Value>) =>
      useBootstrap ? bootstrap(read) : canRead ? start(owner, read) : undefined,
  };
}

export function invalidatePreparedReadOnVisibility(invalidate: () => void) {
  return focusManager.subscribe(invalidate);
}

/** An explicit readiness check owns its response and can be cancelled independently. */
export function startConnectionRead<Value>(
  client: QueryClient,
  read: (signal: AbortSignal) => Promise<Value>,
  { owner, epoch, signal: session }: ConnectionReadScope,
) {
  const queryKey = authorityQueryKey(
    owner,
    epoch,
    session,
    undefined,
    'connection-check',
    ++nextRead,
  );
  let cancelled = false;
  const cancel = () => {
    cancelled = true;
    void client.cancelQueries({ queryKey, exact: true });
  };
  session?.addEventListener('abort', cancel, { once: true });
  let response: { value: Value } | undefined;
  const result = client
    .fetchQuery({
      queryKey,
      queryFn: async ({ signal }) => {
        const request = session ? AbortSignal.any([signal, session]) : signal;
        request.throwIfAborted();
        const value = await read(request);
        request.throwIfAborted();
        response = { value };
        return true;
      },
      networkMode: 'always',
      retry: false,
      gcTime: 0,
    })
    .then(() => {
      if (cancelled || !response || session?.aborted) throw cancelledError();
      return response.value;
    })
    .catch((error: unknown) => {
      if (isCancelledError(error) || session?.aborted) throw cancelledError();
      throw error;
    })
    .finally(() => {
      session?.removeEventListener('abort', cancel);
      client.removeQueries({ queryKey, exact: true });
    });

  return {
    result,
    get cancelled() {
      return cancelled || session?.aborted === true;
    },
    cancel,
  };
}

async function awaitConnectionCheck<Value>(
  request: { result: Promise<Value>; cancelled: boolean; cancel(): void },
  signal: AbortSignal,
): Promise<Value | undefined> {
  const cancel = () => request.cancel();
  signal.addEventListener('abort', cancel, { once: true });
  try {
    const result = await request.result;
    signal.throwIfAborted();
    return request.cancelled ? undefined : result;
  } finally {
    signal.removeEventListener('abort', cancel);
  }
}

export type ConnectionEvidence =
  | { kind: 'report'; result: ConnectionReport; intentId?: string }
  | { kind: 'failure'; cause: unknown };

type ActiveConnection = Parameters<ConnectionClient['check']>[1];
type Check = (
  active: ActiveConnection,
) => ReturnType<typeof startConnectionRead<ConnectionReport>> | undefined;

export function watchConnectionChecks({
  runtime,
  identity,
  retry,
  active,
  held,
  check,
  next,
  deliver,
}: {
  runtime: ReadRuntime;
  identity: ReadIdentity;
  retry: ReturnType<typeof useConnectionRetry>;
  active: () => ActiveConnection;
  held: () => boolean;
  check: Check;
  next: (report: ConnectionReport, active: ActiveConnection) => number | undefined;
  deliver: (evidence: ConnectionEvidence) => void;
}) {
  let failures = 0;
  const wait = (next: number, failed = false) => ({ next, cooldown: next, failed });
  return watchRecovery<ConnectionEvidence>(
    runtime,
    { identity, notBefore: Date.now() + retry.remaining() },
    async (signal, publish) => {
      const floor = retry.remaining();
      if (floor > 0) return wait(floor, true);
      if (held()) return wait(POLL_MS);
      const selected = active();
      const request = check(selected);
      if (!request) return wait(POLL_MS);
      try {
        const result = await awaitConnectionCheck(request, signal);
        if (!result) return wait(POLL_MS);
        failures = 0;
        publish({ kind: 'report', result, intentId: selected?.intent_id });
        const delay = next(result, selected);
        return delay === undefined ? undefined : wait(delay);
      } catch (cause) {
        signal.throwIfAborted();
        if (cause instanceof DOMException && cause.name === 'AbortError') return wait(POLL_MS);
        retry.record(cause);
        publish({ kind: 'failure', cause });
        return wait(retry.delay(++failures), true);
      }
    },
    deliver,
  );
}
