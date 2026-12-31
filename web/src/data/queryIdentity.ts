import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react';
import {
  useAuthenticatedSubject,
  useIdentityUncertain,
  useSessionReadSignal,
} from '../auth/identity';
import type { QueryClient } from '@tanstack/react-query';
// Loading this module makes reads resume when the window regains focus.
import './pageFocus';

export interface QueryAuthority {
  readonly epoch: number;
  readonly ready: boolean;
  readonly client?: QueryClient;
  readonly sessionSignal?: AbortSignal;
  readonly canRead: () => boolean;
}

export const QueryIdentity = createContext<QueryAuthority>({
  epoch: 0,
  ready: true,
  canRead: () => true,
});

function protectedQueries(query: { readonly queryKey: readonly unknown[] }) {
  const [viewer, , source, service, kind] = query.queryKey;
  return viewer !== null || source !== 'scheduled-read' || service !== 'auth' || kind !== 'account';
}

export function useQueryIdentity(
  client: QueryClient,
  epoch: number,
  sessionSignal: AbortSignal | undefined,
  verified: boolean,
  onClear?: (client: QueryClient) => void,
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
      void client.cancelQueries({ predicate: protectedQueries });
      void client.invalidateQueries({ predicate: protectedQueries, refetchType: 'none' });
    };
    sessionSignal?.addEventListener('abort', pause, { once: true });
    return () => sessionSignal?.removeEventListener('abort', pause);
  }, [client, sessionSignal]);

  useEffect(() => {
    if (clearedEpoch === epoch) return;
    let live = true;
    void client.cancelQueries({ predicate: protectedQueries }).then(() => {
      if (!live || committedEpoch.current !== epoch) return;
      client.removeQueries({ predicate: protectedQueries });
      onClear?.(client);
      setClearedEpoch(epoch);
    });
    return () => {
      live = false;
    };
  }, [client, clearedEpoch, epoch, onClear]);

  const ready = verified && clearedEpoch === epoch && !sessionSignal?.aborted;
  return useMemo(
    () => ({
      epoch,
      ready,
      client,
      sessionSignal,
      canRead: () => ready && committedEpoch.current === epoch && !sessionSignal?.aborted,
    }),
    [client, epoch, ready, sessionSignal],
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

export const QueryAuthorityEpoch = createContext(0);
export const QueryIdentityReady = createContext(true);

export function useQuerySession() {
  const subject = useAuthenticatedSubject();
  const signal = useSessionReadSignal();
  const uncertain = useIdentityUncertain();
  const ready = useContext(QueryIdentityReady);
  const epoch = useContext(QueryAuthorityEpoch);
  const subscribe = useCallback(
    (notify: () => void) => {
      signal?.addEventListener('abort', notify);
      return () => signal?.removeEventListener('abort', notify);
    },
    [signal],
  );
  const paused = useSyncExternalStore(
    subscribe,
    () => signal?.aborted === true,
    () => true,
  );
  return { subject, signal, epoch, ready: ready && !uncertain && !paused };
}
