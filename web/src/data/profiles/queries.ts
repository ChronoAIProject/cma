import type { ResourcePage } from '../../api/types';
import { useQuerySession } from '../queryIdentity';
import { useProfileObservation, useProfilePagination, useProfileQueryScope } from './queryEngine';

export function useProfileScope() {
  const { ready, read, keyFor } = useProfileQueryScope();
  // Catalogue commands refresh all catalogue sources within the active session.
  return { ready, read, listKey: keyFor('catalogue', 'list', undefined) };
}

export function useProfileRead<Value>(
  source: object | undefined,
  key: readonly (string | number)[],
  request?: (signal: AbortSignal) => Promise<Value>,
) {
  const { query, ready, reload } = useProfileObservation(
    { source, key, family: 'catalogue' },
    request,
  );
  return {
    value: ready && query.isSuccess ? query.data : undefined,
    error: ready && query.isError ? query.error : undefined,
    loading: !ready || query.isPending || query.isFetching,
    reload,
  };
}

export function useProfilePages<Item extends { readonly id: string }>(
  source: object,
  key: readonly string[],
  request: (cursor: string | undefined, signal: AbortSignal) => Promise<ResourcePage<Item>>,
) {
  const { query, ready, items, loading, hasMore, more, reload } = useProfilePagination(
    { source, key, family: 'catalogue' },
    request,
  );
  return {
    items,
    loading,
    error: ready && query.isError ? query.error : undefined,
    hasMore,
    more,
    reload,
  };
}

export function useProfileViewKey(viewerId?: string) {
  const { subject, epoch } = useQuerySession();
  return JSON.stringify([subject, epoch, viewerId]);
}
