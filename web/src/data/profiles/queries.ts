import { skipToken, useInfiniteQuery, useQuery } from '@tanstack/react-query';
import type { ResourcePage } from '../../api/types';
import { authorityQueryKey } from '../authorityQueryKey';
import { useQuerySession } from '../queryIdentity';
import { useResourceQueryClient } from '../resourceQuery';

type Read<Value> = (signal: AbortSignal) => Promise<Value>;

export function useProfileScope() {
  const session = useQuerySession();
  const cache = useResourceQueryClient();
  const keyFor = (source: object | undefined, ...key: readonly (string | number)[]) =>
    authorityQueryKey(session.subject, session.epoch, session.signal, source, 'profiles', ...key);

  async function read<Value>(signal: AbortSignal, request: Read<Value>) {
    if (!session.ready) throw new DOMException('Profile authority changed.', 'AbortError');
    const scoped = session.signal ? AbortSignal.any([signal, session.signal]) : signal;
    scoped.throwIfAborted();
    const value = await request(scoped);
    scoped.throwIfAborted();
    return value;
  }

  const lists = { queryKey: keyFor(undefined, 'list') };
  return { cache, keyFor, lists, ready: session.ready, read };
}

export function useProfileRead<Value>(
  source: object | undefined,
  key: readonly (string | number)[],
  request?: Read<Value>,
) {
  const scope = useProfileScope();
  const enabled = scope.ready && request !== undefined;
  const query = useQuery(
    // The source and semantic key identify the request within its session.
    // eslint-disable-next-line @tanstack/query/exhaustive-deps
    {
      queryKey: scope.keyFor(source, ...key),
      queryFn: enabled ? ({ signal }) => scope.read(signal, request) : skipToken,
      gcTime: 0,
      retry: false,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
    },
    scope.cache,
  );
  return {
    value: enabled && query.isSuccess ? query.data : undefined,
    error: enabled && query.isError ? query.error : undefined,
    loading: !enabled || query.isPending || query.isFetching,
    reload: () => void query.refetch(),
  };
}

export function useProfilePages<Item extends { readonly id: string }>(
  source: object,
  key: readonly string[],
  request: (cursor: string | undefined, signal: AbortSignal) => Promise<ResourcePage<Item>>,
) {
  const scope = useProfileScope();
  const query = useInfiniteQuery(
    {
      queryKey: scope.keyFor(source, 'list', ...key),
      initialPageParam: [] as readonly string[],
      queryFn: scope.ready
        ? ({ signal, pageParam }) =>
            scope.read(signal, async (scoped) => {
              const page = await request(pageParam.at(-1), scoped);
              if (page.next !== undefined && pageParam.includes(page.next))
                throw new Error('Nonadvancing profile page');
              return page;
            })
        : skipToken,
      getNextPageParam: (last, _pages, cursors) =>
        last.next === undefined ? undefined : [...cursors, last.next],
      gcTime: 0,
      retry: false,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
    },
    scope.cache,
  );
  const items = new Map<string, Item>();
  if (scope.ready) {
    for (const page of query.data?.pages ?? []) {
      for (const item of page.items) if (!items.has(item.id)) items.set(item.id, item);
    }
  }
  const more = () => void query.fetchNextPage({ cancelRefetch: false });
  return {
    items: [...items.values()],
    error: scope.ready && query.isError ? query.error : undefined,
    loading: !scope.ready || query.isPending || query.isFetching,
    hasMore: scope.ready && query.hasNextPage,
    more,
    reload: () => {
      if (query.isFetchNextPageError) more();
      else void query.refetch();
    },
  };
}

export function useProfileViewKey(viewerId?: string) {
  const { subject, epoch } = useQuerySession();
  return JSON.stringify([subject, epoch, viewerId]);
}
