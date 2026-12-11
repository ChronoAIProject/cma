import { QueryClientContext } from '@tanstack/react-query';
import { useContext, useState } from 'react';
import { createQueryClient } from './queryClient';
import { useQuerySession } from './queryIdentity';
import { useAuthorizedQuery } from './useAuthorizedQuery';
import { resourceScopeId } from './sourceIdentity';

export { resourceScopeId } from './sourceIdentity';

export function useResourceQueryClient() {
  const shared = useContext(QueryClientContext);
  // Standalone resource views already accept an explicit client.
  const [local] = useState(() => (shared ? undefined : createQueryClient()));
  return shared ?? local;
}

export function useResourceAuthority() {
  const { subject, signal, epoch, ready } = useQuerySession();
  return { subject, session: signal, epoch, enabled: ready };
}

type QueryOptions<Value> = Parameters<typeof useAuthorizedQuery<Value>>[0];

export function useResourceQuery<Value>(
  source: object | undefined,
  options: Omit<QueryOptions<Value>, 'identity'> & {
    readonly observerOwned?: boolean;
  },
) {
  const { subject, epoch } = useResourceAuthority();
  const client = useResourceQueryClient();
  const { retryKey, key, ...query } = options;
  const resourceKey = ['resources', resourceScopeId(source)];
  return useAuthorizedQuery(
    {
      ...query,
      identity: { userId: subject ?? 'standalone', authEpoch: epoch },
      key: [...resourceKey, ...key],
      retryKey: retryKey ? [...resourceKey, 'retry', ...retryKey] : [...resourceKey, ...key],
    },
    client,
  );
}
