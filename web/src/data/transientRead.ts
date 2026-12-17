import {
  isCancelledError,
  useQueryClient,
  type QueryClient,
  type QueryKey,
} from '@tanstack/react-query';
import { useCallback, useId, useRef } from 'react';
import { authorityQueryKey } from './authorityQueryKey';
import { useResourceAuthority, useResourceQueryClient } from './resourceQuery';

export function isTransientReadCancellation(error: unknown, session?: AbortSignal): boolean {
  return session?.aborted === true || isCancelledError(error);
}

/** The query owns cancellation. The caller alone owns the returned value. */
export function startTransientRead<Value>(
  client: QueryClient,
  queryKey: QueryKey,
  read: (signal: AbortSignal) => Promise<Value>,
  session?: AbortSignal,
  cancellation?: () => Error,
) {
  let result: { value: Value } | undefined;
  let cancelled = false;
  const forget = () => client.removeQueries({ queryKey, exact: true });
  const cancel = () => {
    cancelled = true;
    forget();
  };
  session?.addEventListener('abort', cancel, { once: true });
  const readPrivateValue = async ({ signal }: { signal: AbortSignal }) => {
    const request = session ? AbortSignal.any([session, signal]) : signal;
    request.throwIfAborted();
    const value = await read(request);
    request.throwIfAborted();
    result = { value };
    return true;
  };
  const response = client
    .fetchQuery({
      queryKey,
      queryFn: readPrivateValue,
      networkMode: 'always',
      retry: false,
      gcTime: Infinity,
    })
    .then(() => {
      session?.throwIfAborted();
      if (cancelled || !result) throw new DOMException('Read cancelled.', 'AbortError');
      return result.value;
    })
    .catch((error: unknown) => {
      if (cancellation && isTransientReadCancellation(error, session)) throw cancellation();
      throw error;
    })
    .finally(() => {
      session?.removeEventListener('abort', cancel);
      forget();
    });
  return {
    result: response,
    get cancelled() {
      return cancelled || session?.aborted === true;
    },
    cancel,
  };
}

/** An imperative read has one owner and one lifetime, even for repeated requests. */
export function useTransientRead() {
  const client = useQueryClient(useResourceQueryClient());
  const { enabled, epoch, session, subject } = useResourceAuthority();
  const observer = useId();
  const serial = useRef(0);

  return useCallback(
    function start<Value>(
      owner: string | undefined,
      read: (signal: AbortSignal) => Promise<Value>,
    ) {
      const queryKey = authorityQueryKey(
        subject ?? owner,
        epoch,
        session,
        read,
        'transient-read',
        enabled,
        observer,
        ++serial.current,
      );
      return startTransientRead(
        client,
        queryKey,
        (signal) => {
          if (!enabled || (subject && owner && subject !== owner))
            throw new DOMException('Read authority changed.', 'AbortError');
          return read(signal);
        },
        session,
      );
    },
    [client, enabled, epoch, observer, session, subject],
  );
}
