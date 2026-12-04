import type { ResourcePage } from '../api/types';
import { useProfileObservation, useProfilePagination } from './profiles/queryEngine';

export function useProfileRead<Value>(
  owner: string | undefined,
  source: object,
  key: readonly unknown[],
  read: (signal: AbortSignal) => Promise<Value>,
  enabled = true,
) {
  const { query, ready, reload } = useProfileObservation(
    { owner, source, key, family: 'resource' },
    enabled ? read : undefined,
  );
  return {
    data: ready ? query.data : undefined,
    error: ready && !query.isFetching ? query.error : null,
    fetching: query.isFetching,
    retry: reload,
  };
}

export function useProfilePages<Item extends { readonly id: string }>(
  owner: string | undefined,
  source: object,
  key: readonly unknown[],
  read: (cursor: string | undefined, signal: AbortSignal) => Promise<ResourcePage<Item>>,
  enabled = true,
) {
  const { query, ready, items, loading, hasMore, more, reload } = useProfilePagination(
    { owner, source, key, family: 'resource' },
    read,
    enabled,
  );
  return {
    items,
    loading,
    error: ready && !query.isFetching ? query.error : null,
    next: hasMore,
    more,
    retry: reload,
  };
}
