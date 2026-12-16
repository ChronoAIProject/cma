import { useIsMutating, useMutation, useQueryClient } from '@tanstack/react-query';
import type { Administration, OwnerSandboxQuota } from '@cma/client';
import { useLayoutEffect, useRef } from 'react';
import { useDomainQuery } from './readScope';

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
  const active = useRef<AbortController | null>(null);
  useLayoutEffect(() => {
    const controller = new AbortController();
    active.current = controller;
    return () => {
      controller.abort();
      active.current = null;
    };
  }, [authority, client, owner]);
  const filter = { mutationKey: queryKey, exact: true };
  const saving = useIsMutating(filter) > 0;
  const { mutateAsync } = useMutation({
    mutationKey: queryKey,
    mutationFn: async (input: { revision: number; limit: number | null }) => {
      const controller = active.current;
      if (!controller || !authority.canRead()) throw new DOMException('Inactive', 'AbortError');
      const signal = authority.sessionSignal
        ? AbortSignal.any([controller.signal, authority.sessionSignal])
        : controller.signal;
      const result = await client.admin.changeOwnerSandboxQuota(
        { owner_id: owner, expected_revision: input.revision, limit: input.limit },
        { signal },
      );
      signal.throwIfAborted();
      if (!authority.canRead()) throw new DOMException('Inactive', 'AbortError');
      await cache.cancelQueries({ queryKey, exact: true });
      signal.throwIfAborted();
      cache.setQueryData<OwnerSandboxQuota>(queryKey, (old) =>
        old && old.revision > result.revision ? old : result,
      );
      return result;
    },
    retry: false,
    networkMode: 'always',
    gcTime: 0,
  });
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
      if (!authority.canRead() || cache.isMutating(filter) || query.isFetching) return;
      return mutateAsync({ revision, limit });
    },
  };
}
