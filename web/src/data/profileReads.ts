import { useInfiniteQuery, useQuery } from '@tanstack/react-query';
import { resourceScopeId, useResourceAuthority, useResourceQueryClient } from './resourceQuery';

function useProfileScope(owner: string | undefined, source: object, key: readonly unknown[]) {
  const { subject, session, epoch, enabled } = useResourceAuthority();
  return {
    key: [
      owner ?? subject ?? null,
      'profiles',
      epoch,
      resourceScopeId(source),
      resourceScopeId(session),
      ...key,
    ],
    ready: enabled && (owner === undefined || subject === undefined || owner === subject),
    session,
  };
}

export function useProfileRead<Value>(
  owner: string | undefined,
  source: object,
  key: readonly unknown[],
  read: (signal: AbortSignal) => Promise<Value>,
  enabled = true,
) {
  const { key: queryKey, ready: verified, session } = useProfileScope(owner, source, key);
  const cache = useResourceQueryClient();
  const ready = verified && enabled;
  // Domain callers supply the semantic inputs in key. The function can change with the session signal.
  const query = useQuery(
    // eslint-disable-next-line @tanstack/query/exhaustive-deps
    {
      queryKey,
      queryFn: ({ signal }) => read(session ? AbortSignal.any([signal, session]) : signal),
      enabled: ready,
      retry: false,
      gcTime: 0,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
    },
    cache,
  );
  return {
    data: ready ? query.data : undefined,
    error: ready && !query.isFetching ? query.error : null,
    fetching: query.isFetching,
    retry: () => {
      if (ready && !session?.aborted) void query.refetch({ cancelRefetch: false });
    },
  };
}

type ProfilePage<Item> = { readonly items: readonly Item[]; readonly next?: string };

export function useProfilePages<Item extends { readonly id: string }>(
  owner: string | undefined,
  source: object,
  key: readonly unknown[],
  read: (cursor: string | undefined, signal: AbortSignal) => Promise<ProfilePage<Item>>,
  enabled = true,
) {
  const { key: queryKey, ready: verified, session } = useProfileScope(owner, source, key);
  const cache = useResourceQueryClient();
  const ready = verified && enabled;
  // Domain callers supply the semantic inputs in key, and the cursor is part of the page context.
  const query = useInfiniteQuery(
    // eslint-disable-next-line @tanstack/query/exhaustive-deps
    {
      queryKey,
      queryFn: async ({ pageParam, signal }) => {
        const request = session ? AbortSignal.any([signal, session]) : signal;
        const page = await read(pageParam, request);
        request.throwIfAborted();
        const previous = cache?.getQueryData<{ pageParams: (string | undefined)[] }>(queryKey);
        const current = previous?.pageParams.indexOf(pageParam) ?? -1;
        const earlier = current < 0 ? previous?.pageParams : previous?.pageParams.slice(0, current);
        if (page.next !== undefined && (page.next === pageParam || earlier?.includes(page.next)))
          throw new Error('The profile page did not advance.');
        return page;
      },
      initialPageParam: undefined as string | undefined,
      getNextPageParam: (page) => page.next,
      enabled: ready,
      retry: false,
      gcTime: 0,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
    },
    cache,
  );
  const items = new Map<string, Item>();
  for (const page of ready ? (query.data?.pages ?? []) : []) {
    for (const item of page.items) if (!items.has(item.id)) items.set(item.id, item);
  }
  const more = () => {
    if (ready && !session?.aborted && query.hasNextPage)
      void query.fetchNextPage({ cancelRefetch: false });
  };
  return {
    items: [...items.values()],
    loading: !ready || query.isFetching || query.isPending,
    error: ready && !query.isFetching ? query.error : null,
    next: ready && query.hasNextPage,
    more,
    retry: () => {
      if (!ready || session?.aborted) return;
      if (query.isFetchNextPageError) more();
      else void query.refetch({ cancelRefetch: false });
    },
  };
}
