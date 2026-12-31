import { useIsMutating, useQueryClient } from '@tanstack/react-query';
import type { Administration, OwnerSandboxQuota } from '@cma/client';
import { useLayoutEffect, useMemo, useRef } from 'react';
import { useConcurrentCommands } from '../command';
import { useDomainQuery } from '../readScope';

type OwnerClient = {
  readonly admin: Pick<
    Administration,
    'readOwnerSandboxQuota' | 'changeOwnerSandboxQuota' | 'listOwnerRequests'
  >;
};

const readOptions = {
  gcTime: 0,
  retry: false,
  refetchOnWindowFocus: false,
  refetchOnReconnect: false,
} as const;

export function useOwnerRequests(client: OwnerClient, owner: string, cursor?: string) {
  const query = useDomainQuery(
    'operator',
    client,
    ['owner-requests', owner, cursor],
    (signal) => client.admin.listOwnerRequests(owner, { cursor, limit: 10, signal }),
    readOptions,
  );
  return {
    data: query.isSuccess ? query.data : undefined,
    error: query.error,
    loading: query.isFetching,
    refresh: () => {
      if (query.authority.canRead()) void query.refetch({ cancelRefetch: false });
    },
  };
}

export function useOwnerQuota(client: OwnerClient, owner: string) {
  const cache = useQueryClient();
  const query = useDomainQuery(
    'operator',
    client,
    ['owner-quota', owner],
    (signal) => client.admin.readOwnerSandboxQuota(owner, { signal }),
    readOptions,
  );
  const { authority, queryKey } = query;
  const start = useConcurrentCommands(cache);
  const active = useRef<{ cancel: () => void } | null>(null);
  const scope = useMemo(() => ({ authority, client, owner }), [authority, client, owner]);
  const current = useRef<typeof scope | null>(null);
  useLayoutEffect(() => {
    current.current = scope;
    return () => {
      current.current = null;
      active.current?.cancel();
      active.current = null;
    };
  }, [scope]);
  const filter = { mutationKey: queryKey, exact: true };
  const saving = useIsMutating(filter) > 0;
  return {
    data: query.isSuccess ? query.data : undefined,
    loading: query.isFetching,
    error: query.error,
    saving,
    async refresh() {
      if (!authority.canRead() || cache.isMutating(filter)) return;
      const result = await query.refetch({ cancelRefetch: false });
      return result.isSuccess && authority.canRead() ? result.data : undefined;
    },
    async change(revision: number, limit: number | null) {
      if (
        current.current !== scope ||
        !authority.canRead() ||
        cache.isMutating(filter) ||
        query.isFetching
      )
        return;
      const request = start(async (signal) => {
        if (!authority.canRead()) throw new DOMException('Inactive', 'AbortError');
        const result = await client.admin.changeOwnerSandboxQuota(
          { owner_id: owner, expected_revision: revision, limit },
          { signal },
        );
        signal.throwIfAborted();
        if (!authority.canRead()) throw new DOMException('Inactive', 'AbortError');
        await cache.cancelQueries({ queryKey, exact: true });
        signal.throwIfAborted();
        if (!authority.canRead()) throw new DOMException('Inactive', 'AbortError');
        cache.setQueryData<OwnerSandboxQuota>(queryKey, (old) =>
          old && old.revision > result.revision ? old : result,
        );
        return result;
      }, queryKey);
      active.current = request;
      try {
        return await request.result;
      } finally {
        if (active.current === request) active.current = null;
      }
    },
  };
}
