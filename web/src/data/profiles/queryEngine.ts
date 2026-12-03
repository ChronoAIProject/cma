import { skipToken, useInfiniteQuery, useQuery } from '@tanstack/react-query';
import type { ResourcePage } from '../../api/types';
import { authorityQueryKey } from '../authorityQueryKey';
import { useQuerySession } from '../queryIdentity';
import { useResourceQueryClient } from '../resourceQuery';

type ProfileSource = 'resource' | 'catalogue';
type Read<Value> = (signal: AbortSignal) => Promise<Value>;
type ReadPage<Item> = (
  cursor: string | undefined,
  signal: AbortSignal,
) => Promise<ResourcePage<Item>>;

type ProfileQuery = {
  readonly owner?: string;
  readonly source: object | undefined;
  readonly family: ProfileSource;
  readonly key: readonly unknown[];
};

const queryOptions = {
  gcTime: 0,
  retry: false,
  refetchOnWindowFocus: false,
  refetchOnReconnect: false,
} as const;

export function useProfileQueryScope(owner?: string) {
  const session = useQuerySession();
  const cache = useResourceQueryClient();
  const ready =
    session.ready &&
    (owner === undefined || session.subject === undefined || owner === session.subject);
  const keyFor = (
    family: ProfileSource,
    kind: 'read' | 'list',
    source: object | undefined,
    ...key: readonly unknown[]
  ) =>
    authorityQueryKey(
      owner ?? session.subject,
      session.epoch,
      session.signal,
      source,
      'profiles',
      family,
      kind,
      ...key,
    );
  const canRead = () => ready && !session.signal?.aborted;
  async function read<Value>(signal: AbortSignal, request: Read<Value>) {
    if (!canRead()) throw new DOMException('Profile authority changed.', 'AbortError');
    const scoped = session.signal ? AbortSignal.any([signal, session.signal]) : signal;
    scoped.throwIfAborted();
    const value = await request(scoped);
    scoped.throwIfAborted();
    return value;
  }

  return { cache, ready, canRead, keyFor, read };
}

export function useProfileObservation<Value>(
  { owner, source, family, key }: ProfileQuery,
  request: Read<Value> | undefined,
) {
  const scope = useProfileQueryScope(owner);
  const ready = scope.ready && request !== undefined;
  const query = useQuery(
    // The semantic key and scoped source identify the request.
    // eslint-disable-next-line @tanstack/query/exhaustive-deps
    {
      ...queryOptions,
      queryKey: scope.keyFor(family, 'read', source, ...key),
      queryFn: ready ? ({ signal }) => scope.read(signal, request) : skipToken,
    },
    scope.cache,
  );
  const reload = () => {
    if (ready && scope.canRead()) void query.refetch({ cancelRefetch: false });
  };
  return { query, ready, reload };
}

export function useProfilePagination<Item extends { readonly id: string }>(
  { owner, source, family, key }: ProfileQuery,
  request: ReadPage<Item>,
  enabled = true,
) {
  const scope = useProfileQueryScope(owner);
  const ready = scope.ready && enabled;
  const query = useInfiniteQuery(
    {
      ...queryOptions,
      queryKey: scope.keyFor(family, 'list', source, ...key),
      initialPageParam: [] as readonly string[],
      queryFn: ready
        ? ({ signal, pageParam }) =>
            scope.read(signal, async (scoped) => {
              const page = await request(pageParam.at(-1), scoped);
              if (page.next !== undefined && pageParam.includes(page.next))
                throw new Error('The profile page did not advance.');
              return page;
            })
        : skipToken,
      getNextPageParam: (page, _pages, cursors) =>
        page.next === undefined ? undefined : [...cursors, page.next],
    },
    scope.cache,
  );
  const items = new Map<string, Item>();
  for (const page of ready ? (query.data?.pages ?? []) : []) {
    for (const item of page.items) if (!items.has(item.id)) items.set(item.id, item);
  }
  const more = () => {
    if (ready && scope.canRead() && query.hasNextPage)
      void query.fetchNextPage({ cancelRefetch: false });
  };
  return {
    query,
    ready,
    items: [...items.values()],
    loading: !ready || query.isPending || query.isFetching,
    hasMore: ready && query.hasNextPage,
    more,
    reload: () => {
      if (!ready || !scope.canRead()) return;
      if (query.isFetchNextPageError) more();
      else void query.refetch({ cancelRefetch: false });
    },
  };
}
