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
