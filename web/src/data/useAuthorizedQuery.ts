import {
  hashKey,
  skipToken,
  useQuery,
  useQueryClient,
  type QueryClient,
} from '@tanstack/react-query';
import { useCallback, useEffect, useSyncExternalStore } from 'react';
import type { AuthorizedRead, AuthorizedValue } from './authorizedTypes';
import { observeAuthority, type Observation } from './authorizedObservation';
import { retryFloor } from './authorizedRetry';
import { subscribeForeground } from './foreground';
import { useQuerySession } from './queryIdentity';

export interface AuthorizedIdentity {
  readonly userId: string;
  readonly authEpoch: number;
}

interface Options<Value> {
  readonly identity: AuthorizedIdentity | undefined;
  /** A retry group can span several readers of the same authority. */
  readonly retryKey?: Options<Value>['key'];
  /** Include every resource and request input that changes the reader's result. */
  readonly key: readonly (string | number | boolean | null)[];
  readonly read: ((signal: AbortSignal) => Promise<AuthorizedValue<Value>>) | undefined;
  readonly retainStale?: boolean;
  readonly retryWhen?: Parameters<typeof observeAuthority<Value>>[0]['retryWhen'];
}

const visible = () => document.visibilityState !== 'hidden';

export function useAuthorizedQuery<Value>(
  { identity, key, read, retainStale, retryWhen, retryKey }: Options<Value>,
  queryClient?: QueryClient,
) {
  const client = useQueryClient(queryClient);
  const cache = client.getQueryCache();
  const session = useQuerySession();
  const enabled =
    identity !== undefined &&
    read !== undefined &&
    session.ready &&
    (session.subject === undefined ||
      (identity.userId === session.subject && identity.authEpoch === session.epoch));
  const retryScope = hashKey([identity?.userId, identity?.authEpoch, ...(retryKey ?? key)]);
  const queryKey = [
    enabled ? identity.userId : null,
    'authorized',
    enabled ? identity.authEpoch : null,
    ...key,
  ];
  const hash = hashKey(queryKey);
  useQuery(
    // Caller keys encode the reader's inputs. The function, cancellation signal,
    // client, and retry policy are runtime controls for the same read.
    // eslint-disable-next-line @tanstack/query/exhaustive-deps
    {
      queryKey,
      queryKeyHashFn: hashKey,
      queryFn: enabled
        ? ({ signal }) =>
            observeAuthority({
              read,
              signal: session.signal ? AbortSignal.any([signal, session.signal]) : signal,
              retry: { client, scope: retryScope },
              previous: cache.get<Observation<Value>>(hash)?.state.data,
              retryWhen,
            })
        : skipToken,
      enabled: () => enabled && visible(),
      retry: false,
      // Authorization outcomes include their own wall-clock retry and expiry.
      gcTime: 0,
      staleTime: 0,
      initialData: undefined,
      placeholderData: undefined,
      structuralSharing: false,
      networkMode: 'always',
      refetchOnMount: false,
      refetchOnReconnect: false,
      refetchOnWindowFocus: false,
      refetchInterval: (query) =>
        query.state.data?.kind === 'failure' && query.state.data.error.retryAt ? false : 30_000,
      refetchIntervalInBackground: false,
      // Publish directly from the cache. A queued observer notification can
      // arrive a frame after an authorization refusal or a scope change.
      notifyOnChangeProps: [],
    },
    client,
  );
  // gcTime 0 still schedules a timeout. Evict immediately so a same-tick
  // remount cannot see the previous observer's value.
  useEffect(
    () =>
      cache.subscribe((event) => {
        if (
          event.type === 'observerRemoved' &&
          event.query.queryKey[1] === 'authorized' &&
          event.query.getObserversCount() === 0
        )
          cache.remove(event.query);
      }),
    [cache],
  );
  const subscribe = useCallback(
    (notify: () => void) =>
      cache.subscribe((event) => {
        if (event.query.queryHash !== hash) return;
        if (event.type === 'updated' || event.type === 'removed') notify();
      }),
    [cache, hash],
  );
  const snapshot = useCallback(() => cache.get<Observation<Value>>(hash)?.state, [cache, hash]);
  const current = useSyncExternalStore(subscribe, snapshot, snapshot);
  const observation = enabled ? current?.data : undefined;
  const lease = observation?.kind === 'failure' ? observation.retained : observation;
  const retryAt = observation?.kind === 'failure' ? observation.error.retryAt : undefined;

  const check = useCallback(
    (manual = false) => {
      if (!enabled || session.signal?.aborted) return;
      const query = cache.get<Observation<Value>>(hash);
      const data = query?.state.data;
      const lease = data?.kind === 'failure' ? data.retained : data;
      if (query && data?.kind === 'failure' && lease && lease.deadline <= Date.now())
        query.setData({ ...data, retained: undefined }, { manual: true });
      if (data?.kind === 'authorized' && (data.deadline <= Date.now() || (manual && !retainStale)))
        // Reset discards the lease and aborts any in-flight refresh.
        query?.reset();
      if (manual && data?.kind === 'failure' && data.error.retryAt === undefined) query?.reset();
      if (!visible()) return;
      if ((retryFloor(client, retryScope)?.retryAt ?? 0) > Date.now()) return;
      void client.refetchQueries(
        { predicate: (candidate) => candidate.queryHash === hash },
        { cancelRefetch: false },
      );
    },
    [cache, client, enabled, hash, retainStale, retryScope, session.signal],
  );

  useEffect(() => {
    if (!enabled) return;
    return subscribeForeground(() => check());
  }, [check, enabled]);

  useEffect(() => {
    let expire: ReturnType<typeof setTimeout> | undefined;
    const checkExpiry = () => {
      if (!lease) return;
      const remaining = lease.deadline - Date.now();
      if (remaining > 0) expire = setTimeout(checkExpiry, remaining);
      else check();
    };
    if (lease) expire = setTimeout(checkExpiry, Math.max(0, lease.deadline - Date.now()));
    const refresh =
      observation?.kind === 'authorized' && observation.refreshAt !== undefined
        ? setTimeout(check, Math.max(250, observation.refreshAt - Date.now()))
        : undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    const retryWhenAllowed = () => {
      // A different query in this retry scope can extend the deadline.
      const remaining = (retryFloor(client, retryScope)?.retryAt ?? 0) - Date.now();
      if (remaining > 0) retry = setTimeout(retryWhenAllowed, remaining);
      else check();
    };
    if (retryAt !== undefined)
      retry = setTimeout(retryWhenAllowed, Math.max(0, retryAt - Date.now()));
    return () => {
      clearTimeout(expire);
      clearTimeout(refresh);
      clearTimeout(retry);
    };
  }, [check, client, lease, observation, retryAt, retryScope]);

  const refreshing = current?.fetchStatus === 'fetching';
  const state = project(observation, retainStale, refreshing);
  const reload = useCallback(() => check(true), [check]);
  return { state, reload, refreshing: state.status === 'ready' && refreshing };
}

function project<Value>(
  observation: Observation<Value> | undefined,
  retainStale: boolean | undefined,
  refreshing: boolean,
): AuthorizedRead<Value> {
  if (!observation) return { status: 'loading' };
  if (observation.kind === 'authorized')
    return observation.deadline > Date.now()
      ? {
          status: 'ready',
          value: observation.value,
          ...(retainStale && refreshing ? { stale: true } : {}),
        }
      : { status: 'loading' };
  const { error, retained } = observation;
  return retainStale && retained && retained.deadline > Date.now()
    ? {
        status: 'ready',
        value: retained.value,
        stale: true,
        refreshError: error.message,
        retainedUntil: retained.deadline,
        retryAt: error.retryAt,
      }
    : error;
}
