import { ApiError } from '@cma/client';
import { hashKey, skipToken, useQuery, useQueryClient } from '@tanstack/react-query';
import { useCallback, useEffect, useId, useState, useSyncExternalStore } from 'react';
import type { DocumentsClient } from '../../api/documents';
import { resourceScopeId, useResourceQueryClient } from '../resourceQuery';
import { useQuerySession } from '../queryIdentity';
import { clearObservedRetryFloor, rememberRetryFloor, waitForRetryFloor } from '../authorizedRetry';

const quotaRefreshIntervalMs = 3_000;
const quotaRefreshAttempts = 5;

export function useDocumentQuery<Value>(
  client: DocumentsClient,
  scope: readonly (string | number | undefined)[],
  read: ((signal: AbortSignal) => Promise<Value>) | undefined,
  viewer?: string,
  poll?: (value: Value | undefined, updates: number) => number | false,
) {
  const queryClient = useQueryClient(useResourceQueryClient());
  const session = useQuerySession();
  const observer = useId();
  const enabled = session.ready && (!viewer || !session.subject || viewer === session.subject);
  const owner = session.subject ?? viewer ?? observer;
  const source = resourceScopeId(client);
  const lifetime = resourceScopeId(session.signal);
  const authority = JSON.stringify([owner, session.epoch, source]);
  const generation = JSON.stringify([authority, lifetime, enabled]);
  const observerScope = [owner, session.epoch, 'documents', source, lifetime, observer];
  const key = [...observerScope, enabled && read !== undefined, ...scope];
  const hash = hashKey(key);
  const cache = queryClient.getQueryCache();
  const readInSession =
    enabled && read
      ? async ({ signal }: { signal: AbortSignal }) => {
          const scoped = session.signal ? AbortSignal.any([signal, session.signal]) : signal;
          scoped.throwIfAborted();
          const result = await read(scoped);
          scoped.throwIfAborted();
          return result;
        }
      : skipToken;
  useQuery(
    {
      // The observer isolates reads carrying an optional share token without keying on the token.
      queryKey: key,
      queryKeyHashFn: hashKey,
      queryFn: readInSession,
      gcTime: 0,
      notifyOnChangeProps: [],
      retry: false,
      // Document changes are reconciled against the explicit editing revision.
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      refetchInterval: poll
        ? ({ state }) =>
            state.status === 'success' ? poll(state.data, state.dataUpdateCount) : false
        : false,
      refetchIntervalInBackground: false,
    },
    queryClient,
  );
  const subscribe = useCallback(
    (notify: () => void) =>
      cache.subscribe((event) => {
        if (
          event.query.queryHash === hash &&
          (event.type === 'updated' || event.type === 'removed')
        )
          notify();
      }),
    [cache, hash],
  );
  const snapshot = useCallback(() => cache.get<Value>(hash)?.state, [cache, hash]);
  const current = useSyncExternalStore(subscribe, snapshot, snapshot);
  return {
    data: enabled && read && current?.status === 'success' ? current.data : undefined,
    error: enabled && read ? current?.error : undefined,
    pending: !enabled || !read || current?.status === 'pending' || current === undefined,
    enabled,
    generation,
    authority,
    cancel: () => void queryClient.cancelQueries({ queryKey: observerScope }),
  };
}

export function useDocumentQuotaQuery(
  client: DocumentsClient,
  deletedDocumentId: string | undefined,
  revision: number,
  viewer: string,
) {
  const cache = useQueryClient(useResourceQueryClient());
  const retryScope = JSON.stringify(['document-quota', viewer, resourceScopeId(client)]);
  const quota = client.quota;
  return useDocumentQuery(
    client,
    ['quota', deletedDocumentId, revision],
    quota
      ? async (signal) => {
          // Refresh starts a new observation without bypassing a server deadline.
          const observed = await waitForRetryFloor(cache, retryScope, signal);
          try {
            const value = await quota({ deletedDocumentId, signal });
            signal.throwIfAborted();
            clearObservedRetryFloor(cache, retryScope, observed);
            return value;
          } catch (error) {
            signal.throwIfAborted();
            if (error instanceof ApiError && (error.status === 429 || error.status === 503)) {
              const delay = error.retryAfterMs ?? 0;
              if (Number.isSafeInteger(delay) && delay > 0 && delay <= 2_147_483_647) {
                rememberRetryFloor(cache, retryScope, {
                  retryAt: Date.now() + delay,
                  failures: 1,
                  httpStatus: error.status,
                });
              }
            }
            throw error;
          }
        }
      : undefined,
    viewer,
    (value, updates) =>
      value?.state === 'ready' &&
      value.reclaim_state === 'pending' &&
      updates <= quotaRefreshAttempts
        ? quotaRefreshIntervalMs
        : false,
  );
}

export function useDocumentSearch(query: string): string {
  const [settled, setSettled] = useState(query);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(query), query ? 200 : 0);
    return () => clearTimeout(timer);
  }, [query]);
  return settled;
}

export function useDocumentDetail(
  client: DocumentsClient,
  id: string,
  viewer: string,
  shareToken: string | undefined,
  revision: number,
  enabled: boolean,
) {
  return useDocumentQuery(
    client,
    ['detail', id, revision],
    enabled
      ? async (signal) => {
          const document = await client.read(id, { shareToken, signal });
          signal.throwIfAborted();
          const source = await client.source(id, {
            shareToken,
            revision: document.source_revision,
            signal,
          });
          return { document, source };
        }
      : undefined,
    viewer,
  );
}
