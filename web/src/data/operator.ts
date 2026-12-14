import { hashKey, useInfiniteQuery, useQueryClient } from '@tanstack/react-query';
import { useContext } from 'react';
import { ApiError, TransportError } from '@cma/client';
import type {
  EffectiveConfigService,
  MarketplaceSummary,
  ProfileKind,
  StoredPlatformSettings,
  WarmPoolList,
  WarmPoolView,
} from '@cma/client';
import type { OperatorClient } from '../operator/client';
import { operatorFailure } from '../operator/failure';
import { QueryIdentity, runQueryRead } from './queryIdentity';
import { useDomainQuery, useReadScope } from './readScope';

export function useEffectiveConfig(
  client: { admin: Pick<OperatorClient['admin'], 'readEffectiveConfig'> },
  service: EffectiveConfigService,
) {
  return useDomainQuery(
    'operator',
    client,
    ['effective-config', service],
    async (signal) => {
      try {
        return await client.admin.readEffectiveConfig(service, { signal });
      } catch (error) {
        // Older servers lack this endpoint. Keep the absence stable while the panel is open.
        if (error instanceof ApiError && error.status === 404) return null;
        throw error;
      }
    },
    { retry: false, gcTime: 0, staleTime: (query) => (query.state.data === null ? 'static' : 0) },
  );
}

export function usePlatformSettings(client: OperatorClient, enabled = true) {
  const clientCache = useQueryClient();
  type Observation =
    { kind: 'current'; value: StoredPlatformSettings } | { kind: 'unavailable'; error: unknown };
  const query = useDomainQuery<Observation>(
    'operator',
    client,
    ['platform-settings'],
    async (signal) => {
      try {
        return { kind: 'current', value: await client.admin.readSettings({ signal }) };
      } catch (error) {
        signal.throwIfAborted();
        if (
          error instanceof TransportError ||
          (error instanceof ApiError && (error.isRetryable || error.status === 408))
        )
          throw error;
        // Replace the last observation on refusal so a later outage cannot expose it.
        return { kind: 'unavailable', error };
      }
    },
    { enabled, retry: false, gcTime: 0, refetchOnWindowFocus: false },
  );
  const observation = query.authority.ready
    ? query.data
    : clientCache.getQueryData<Observation>(query.queryKey);
  return {
    ...query,
    data: query.data?.kind === 'current' ? query.data.value : undefined,
    error: query.error ?? (query.data?.kind === 'unavailable' ? query.data.error : null),
    editorBasis: observation?.kind === 'current' ? observation.value : undefined,
    editorScope: hashKey(query.queryKey),
  };
}

export function useOperatorSandbox(client: OperatorClient, id: string, after: number) {
  const cache = useQueryClient();
  const current = useDomainQuery(
    'operator',
    client,
    ['sandbox', id, after],
    async (signal) => {
      const [detail, events] = await Promise.all([
        client.admin.readSandbox(id, { signal }),
        client.admin.sandboxEvents(id, { after, limit: 50, signal }),
      ]);
      return { detail, events };
    },
    { retry: false, gcTime: 0 },
  );
  return {
    ...current,
    update: (
      update: (
        detail: NonNullable<typeof current.data>['detail'],
      ) => NonNullable<typeof current.data>['detail'],
    ) => {
      if (!current.authority.canRead()) return;
      cache.setQueryData<typeof current.data>(current.queryKey, (value) =>
        value === undefined ? undefined : { ...value, detail: update(value.detail) },
      );
    },
  };
}

export function useActivityActors(client: OperatorClient, search: string, enabled: boolean) {
  return useDomainQuery(
    'operator',
    client,
    ['activity-actors', search],
    (signal) => client.admin.searchActivityActors(search, { signal }),
    { enabled, retry: false, gcTime: 0, refetchOnWindowFocus: false },
  );
}

export function useBindingObservations(client: OperatorClient) {
  return useDomainQuery(
    'operator',
    client,
    ['binding-holds'],
    (signal) => client.admin.bindingHolds({ signal, timeoutMs: 10_000 }),
    { retry: false, gcTime: 0, refetchOnWindowFocus: false, refetchOnReconnect: false },
  );
}

export function useOperatorReadActions(client: OperatorClient) {
  const queryClient = useQueryClient();
  const scope = useReadScope('operator', client);
  const authority = useContext(QueryIdentity);
  const read = <Value>(
    key: readonly unknown[],
    request: (signal: AbortSignal) => Promise<Value>,
  ) => {
    if (!authority.canRead())
      return Promise.reject(new Error('The operator identity is changing.'));
    // The explicit key includes every request input and the authorization epoch.
    // eslint-disable-next-line @tanstack/query/exhaustive-deps
    return queryClient.fetchQuery({
      queryKey: [...scope, 'explicit', ...key],
      queryFn: ({ signal }) => runQueryRead(authority, signal, request),
      staleTime: 0,
      gcTime: 0,
      retry: false,
    });
  };
  return {
    settings: async () => {
      const value = await read(['settings'], (signal) => client.admin.readSettings({ signal }));
      if (authority.canRead()) {
        queryClient.setQueryData([...scope, 'platform-settings'], { kind: 'current', value });
      }
      return value;
    },
    spend: () => read(['spend'], (signal) => client.admin.readSpend({ signal })),
    pools: () => read(['warm-pools'], (signal) => client.admin.listWarmPools({ signal })),
    sandbox: (id: string) =>
      read(['sandbox', id], (signal) => client.admin.readSandbox(id, { signal })),
    idlePreview: (cursor: string | undefined) =>
      read(['idle-sandbox-preview', cursor], (signal) =>
        client.admin.previewAutoPause({ limit: 25, cursor, signal }),
      ),
  };
}

export function useDefaultProfiles(client: OperatorClient, kind: ProfileKind, search: string) {
  const cache = useQueryClient();
  const scope = useReadScope('operator', client);
  const authority = useContext(QueryIdentity);
  const queryKey = [...scope, 'default-profiles', kind, search];
  // The scope includes the authorization epoch, and page parameters are tracked by the query.
  // eslint-disable-next-line @tanstack/query/exhaustive-deps
  const query = useInfiniteQuery({
    queryKey,
    queryFn: ({ pageParam, signal }) =>
      runQueryRead(authority, signal, (signal) =>
        client.listPublicProfiles(kind, {
          q: search || undefined,
          cursor: pageParam,
          limit: 50,
          signal,
        }),
      ),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page, _, cursor, cursors) =>
      page.next && page.next !== cursor && !cursors.includes(page.next) ? page.next : undefined,
    enabled: authority.ready,
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: false,
  });
  const items = new Map<string, MarketplaceSummary>();
  for (const page of authority.ready ? (query.data?.pages ?? []) : []) {
    for (const item of page.items) {
      const key = JSON.stringify([item.id, item.latest_revision]);
      if (!items.has(key)) items.set(key, item);
    }
  }
  return {
    items: [...items.values()],
    next: authority.ready && query.hasNextPage,
    loading: query.isFetching,
    error: !authority.ready || query.error === null ? undefined : operatorFailure(query.error),
    more: () => {
      if (authority.canRead()) void query.fetchNextPage({ cancelRefetch: false });
    },
    refresh: () => {
      if (!authority.canRead()) return;
      cache.setQueryData<typeof query.data>(
        queryKey,
        (current) =>
          current && {
            pages: current.pages.slice(0, 1),
            pageParams: current.pageParams.slice(0, 1),
          },
      );
      void query.refetch();
    },
  };
}

export function useWarmPools(client: OperatorClient) {
  const cache = useQueryClient();
  const query = useDomainQuery(
    'operator',
    client,
    ['warm-pools'],
    (signal) => client.admin.listWarmPools({ signal }),
    { retry: false, refetchInterval: 10_000, refetchIntervalInBackground: false },
  );
  return {
    data: query.data,
    error: query.error,
    isPending: query.isPending,
    isFetching: query.isFetching,
    refetch: query.refetch,
    accept: async (pool: WarmPoolView) => {
      if (!query.authority.canRead()) return;
      const wasRefreshing = cache.getQueryState(query.queryKey)?.fetchStatus === 'fetching';
      await cache.cancelQueries({ queryKey: query.queryKey, exact: true });
      if (!query.authority.canRead()) return;
      const slot = pool.machine ? 'machine_selectable_pool_id' : 'default_selectable_pool_id';
      const disabling =
        pool.target_replicas === 0 &&
        cache.getQueryData<WarmPoolList>(query.queryKey)?.[slot] === pool.id;
      cache.setQueryData<WarmPoolList>(query.queryKey, (current) =>
        current === undefined
          ? current
          : {
              ...current,
              items: current.items.some((item) => item.id === pool.id)
                ? current.items.map((item) =>
                    item.id === pool.id
                      ? { ...pool, current_runtime: pool.current_runtime ?? item.current_runtime }
                      : item,
                  )
                : [...current.items, pool],
            },
      );
      if (wasRefreshing || disabling)
        void cache.invalidateQueries({ queryKey: query.queryKey, exact: true });
    },
    refreshSelection: async (runtime: 'standard' | 'machine') => {
      if (!query.authority.canRead()) return;
      await cache.cancelQueries({ queryKey: query.queryKey, exact: true });
      if (!query.authority.canRead()) return;
      // A write receipt cannot prove which pool owns the slot now, even on replay.
      cache.setQueryData<WarmPoolList>(query.queryKey, (current) => {
        if (!current) return current;
        const next = { ...current };
        delete next[
          runtime === 'machine' ? 'machine_selectable_pool_id' : 'default_selectable_pool_id'
        ];
        return next;
      });
      await cache.invalidateQueries({ queryKey: query.queryKey, exact: true });
    },
  };
}
