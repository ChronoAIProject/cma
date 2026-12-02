import { QueryClientContext } from '@tanstack/react-query';
import { useContext, useId, useState } from 'react';
import { createQueryClient } from './queryClient';
import { useQuerySession } from './queryIdentity';
import { useAuthorizedQuery } from './useAuthorizedQuery';

const scopes = new WeakMap<object, number>();
let nextScope = 0;

export function resourceScopeId(source: object | undefined) {
  if (!source) return null;
  let id = scopes.get(source);
  if (id === undefined) {
    id = ++nextScope;
    scopes.set(source, id);
  }
  return id;
}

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
  options: Omit<QueryOptions<Value>, 'identity' | 'retryKey'> & {
    readonly observerOwned?: boolean;
    readonly retryScope?: object;
  },
) {
  const { subject, session, epoch } = useResourceAuthority();
  const client = useResourceQueryClient();
  const observer = useId();
  const { observerOwned, retryScope, key, ...query } = options;
  const resourceKey = ['resources', resourceScopeId(source), observerOwned ? observer : null];
  return useAuthorizedQuery(
    {
      ...query,
      identity: { userId: subject ?? observer, authEpoch: epoch },
      key: [
        'resources',
        resourceScopeId(source),
        resourceScopeId(session),
        observerOwned ? observer : null,
        ...key,
      ],
      retryKey: retryScope
        ? [...resourceKey, 'retry', resourceScopeId(retryScope)]
        : [...resourceKey, ...key],
    },
    client,
  );
}
