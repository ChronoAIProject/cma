import { skipToken, useInfiniteQuery, useQuery, type InfiniteData } from '@tanstack/react-query';
import type { ResourcePage } from '../api/types';
import type { TriggerPublisherClient } from '../trigger-publisher/client';
import { resourceScopeId, useResourceAuthority, useResourceQueryClient } from './resourceQuery';

const readOptions = {
  retry: false,
  gcTime: 0,
  staleTime: Infinity,
  refetchOnWindowFocus: false,
  refetchOnReconnect: false,
  networkMode: 'always',
} as const;

function usePublisherScope(client: TriggerPublisherClient) {
  const { enabled, epoch, session, subject } = useResourceAuthority();
  const prefix = [
    subject ?? null,
    'publisher',
    epoch,
    resourceScopeId(client),
    resourceScopeId(session),
  ];
  return { enabled, session, prefix };
}

async function readPublisher<Value>(
  signal: AbortSignal,
  session: AbortSignal | undefined,
  read: (signal: AbortSignal) => Promise<Value>,
) {
  const request = session ? AbortSignal.any([signal, session]) : signal;
  request.throwIfAborted();
  const result = await read(request);
  request.throwIfAborted();
  return result;
}

export function usePublisherRead<Value>(
  client: TriggerPublisherClient,
  key: readonly (string | number | null)[],
  read: ((signal: AbortSignal) => Promise<Value>) | undefined,
) {
  const queryClient = useResourceQueryClient();
  const { enabled, session, prefix } = usePublisherScope(client);
  const query = useQuery(
    // The key includes the session and the request inputs supplied by the caller.
    // eslint-disable-next-line @tanstack/query/exhaustive-deps
    {
      queryKey: [...prefix, ...key],
      queryFn: enabled && read ? ({ signal }) => readPublisher(signal, session, read) : skipToken,
      ...readOptions,
    },
    queryClient,
  );
  const visible = enabled && read !== undefined;
  return {
    data: visible ? query.data : undefined,
    failed: visible && query.isError,
    active: enabled,
    authorityKey: JSON.stringify(prefix),
  };
}

// TanStack uses one signal for all pages in a fetch, including a full refetch.
const traversalCursors = new WeakMap<AbortSignal, Set<string | undefined>>();

export function usePublisherPages<Item>(
  client: TriggerPublisherClient,
  key: readonly (string | number | null)[],
  read: (cursor: string | undefined, signal: AbortSignal) => Promise<ResourcePage<Item>>,
  identify: (item: Item) => string,
) {
  const queryClient = useResourceQueryClient();
  const { enabled, session, prefix } = usePublisherScope(client);
  const queryKey = [...prefix, ...key];
  const query = useInfiniteQuery(
    // The key includes the session and the request inputs supplied by the caller.
    // eslint-disable-next-line @tanstack/query/exhaustive-deps
    {
      queryKey,
      enabled,
      initialPageParam: undefined as string | undefined,
      queryFn: async ({ signal, pageParam, client: cache, queryKey: key }) => {
        let visited = traversalCursors.get(signal);
        if (!visited) {
          // A continuation extends the accepted pages. A refetch rebuilds them from the first page.
          const accepted =
            pageParam === undefined
              ? undefined
              : cache.getQueryData<InfiniteData<ResourcePage<Item>, string | undefined>>(key);
          visited = new Set(accepted?.pageParams);
          traversalCursors.set(signal, visited);
        }
        visited.add(pageParam);
        const page = await readPublisher(signal, session, (request) => read(pageParam, request));
        if (page.next !== undefined && visited.has(page.next))
          throw new Error('Publisher pagination did not advance.');
        return page;
      },
      getNextPageParam: (page) => page.next,
      ...readOptions,
    },
    queryClient,
  );
  const items = new Map<string, Item>();
  for (const page of (enabled ? query.data?.pages : undefined) ?? []) {
    for (const item of page.items) {
      const id = identify(item);
      if (!items.has(id)) items.set(id, item);
    }
  }
  return {
    items: [...items.values()],
    loading: !enabled || query.isPending || query.isFetching,
    failed: enabled && query.isError,
    failedMore: enabled && query.isFetchNextPageError,
    hasMore: enabled && query.hasNextPage,
    more: () => query.fetchNextPage({ cancelRefetch: false }),
  };
}
