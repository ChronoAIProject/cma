import { useInfiniteQuery } from '@tanstack/react-query';
import { useContext, useId, useState } from 'react';
import type { Bot } from '@cma/client';
import { denied, type BotClient } from '../../bots/model';
import { QueryIdentity, runQueryRead, useQuerySession } from '../queryIdentity';

const sources = new WeakMap<BotClient, number>();
let nextSource = 0;

function sourceKey(client: BotClient) {
  const existing = sources.get(client);
  if (existing !== undefined) return existing;
  const next = ++nextSource;
  sources.set(client, next);
  return next;
}

export function useGatewayConsumers(client: BotClient, viewer: string | undefined) {
  const authority = useContext(QueryIdentity);
  const scope = useQuerySession();
  const instance = useId();
  const [revision, setRevision] = useState(0);
  const source = sourceKey(client);
  const enabled =
    viewer !== undefined &&
    authority.ready &&
    scope.ready &&
    (scope.subject === undefined || scope.subject === viewer);
  const identity = JSON.stringify([viewer, authority.epoch, scope.epoch, source]);
  // The source key represents the client without serializing it into the cache.
  const query = useInfiniteQuery(
    // eslint-disable-next-line @tanstack/query/exhaustive-deps
    {
      queryKey: [
        viewer,
        'gateway-consumers',
        authority.epoch,
        scope.epoch,
        source,
        instance,
        revision,
      ],
      enabled,
      queryFn: ({ signal, pageParam }) =>
        runQueryRead(
          authority,
          scope.signal ? AbortSignal.any([signal, scope.signal]) : signal,
          (active) => client.bots.list({ after: pageParam, limit: 50, signal: active }),
        ),
      initialPageParam: undefined as string | undefined,
      getNextPageParam: (last) => last.next_after ?? undefined,
      retry: false,
      gcTime: 0,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
    },
  );
  const refused = denied(query.error);
  const [retained, setRetained] = useState<{
    identity: string;
    data?: typeof query.data;
    error?: unknown;
    errorRevision?: number;
  }>({ identity });
  if (identity !== retained.identity || (!enabled && (retained.data || retained.error))) {
    setRetained({ identity });
  } else if (enabled && !query.isFetching && (query.isSuccess || query.isError)) {
    const data = refused ? undefined : (query.data ?? retained.data);
    if (
      data !== retained.data ||
      query.error !== retained.error ||
      (query.isError && retained.errorRevision !== query.errorUpdatedAt)
    ) {
      setRetained({ identity, data, error: query.error, errorRevision: query.errorUpdatedAt });
    }
  }
  const error = enabled && retained.identity === identity ? retained.error : undefined;
  const pages =
    enabled && !refused
      ? (query.data ?? (retained.identity === identity ? retained.data : undefined))?.pages
      : undefined;
  const entries = new Map<string, Bot>();
  for (const page of pages ?? []) {
    for (const item of page.items) entries.set(item.bot_id, item);
  }

  return {
    items: [...entries.values()],
    next: pages?.at(-1)?.next_after ?? undefined,
    busy: !enabled || query.isPending || query.isFetching,
    error:
      error instanceof Error ? error.message : error ? 'Consumers could not be loaded.' : undefined,
    errorRevision: retained.errorRevision,
    refresh: () => {
      if (enabled && authority.canRead()) setRevision((value) => value + 1);
    },
    loadMore: () => {
      if (enabled && authority.canRead() && query.hasNextPage && !query.isFetching) {
        void query.fetchNextPage({ cancelRefetch: false });
      }
    },
  };
}
