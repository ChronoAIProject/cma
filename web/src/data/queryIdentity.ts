import { createContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { QueryClient } from '@tanstack/react-query';

export interface QueryAuthority {
  readonly epoch: number;
  readonly ready: boolean;
  readonly sessionSignal?: AbortSignal;
  readonly canRead: () => boolean;
}

export const QueryIdentity = createContext<QueryAuthority>({
  epoch: 0,
  ready: true,
  canRead: () => true,
});

export function useQueryIdentity(
  client: QueryClient,
  epoch: number,
  sessionSignal: AbortSignal,
  verified: boolean,
): QueryAuthority {
  const committedEpoch = useRef<number | null>(null);
  const [clearedEpoch, setClearedEpoch] = useState(epoch);

  useLayoutEffect(() => {
    committedEpoch.current = epoch;
    return () => {
      committedEpoch.current = null;
    };
  }, [epoch]);

  useLayoutEffect(() => {
    const pause = () => {
      // A session recheck revokes pending observations immediately, even when
      // Auth still retains the account and drafts for an outage.
      void client.cancelQueries();
      void client.invalidateQueries({ refetchType: 'none' });
    };
    sessionSignal.addEventListener('abort', pause, { once: true });
    return () => sessionSignal.removeEventListener('abort', pause);
  }, [client, sessionSignal]);

  useEffect(() => {
    if (clearedEpoch === epoch) return;
    let live = true;
    void client.cancelQueries().then(() => {
      if (!live || committedEpoch.current !== epoch) return;
      client.clear();
      setClearedEpoch(epoch);
    });
    return () => {
      live = false;
    };
  }, [client, clearedEpoch, epoch]);

  const ready = verified && clearedEpoch === epoch && !sessionSignal.aborted;
  return useMemo(
    () => ({
      epoch,
      ready,
      sessionSignal,
      canRead: () => ready && committedEpoch.current === epoch && !sessionSignal.aborted,
    }),
    [epoch, ready, sessionSignal],
  );
}

export async function runQueryRead<Value>(
  authority: QueryAuthority,
  querySignal: AbortSignal,
  read: (signal: AbortSignal) => Promise<Value>,
): Promise<Value> {
  if (!authority.canRead()) throw new DOMException('Identity verification paused', 'AbortError');
  const signal = authority.sessionSignal
    ? AbortSignal.any([querySignal, authority.sessionSignal])
    : querySignal;
  signal.throwIfAborted();
  const value = await read(signal);
  signal.throwIfAborted();
  if (!authority.canRead()) throw new DOMException('Identity verification paused', 'AbortError');
  return value;
}
