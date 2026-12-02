import {
  focusManager,
  hashKey,
  useQuery,
  useQueryClient,
  type UseQueryOptions,
} from '@tanstack/react-query';
import { useContext, useEffect, useSyncExternalStore } from 'react';
import { useAuthenticatedSubject } from '../auth/context';
import { UsageReportOwnerContext } from '../usage/metrics/reportOwner';
import { QueryIdentityReady } from './queryIdentity';

const sources = new WeakMap<object, number>();
let nextSource = 0;
const subscribeToFocus = (changed: () => void) => focusManager.subscribe(changed);
const isFocused = () => focusManager.isFocused();

function sourceKey(source: object) {
  let key = sources.get(source);
  if (key === undefined) {
    key = nextSource++;
    sources.set(source, key);
  }
  return key;
}

export function useReadScope(domain: 'operator' | 'usage', source: object) {
  const subject = useAuthenticatedSubject();
  const owner = useContext(UsageReportOwnerContext);
  return [owner.principal ?? subject ?? null, domain, owner.cacheKey, sourceKey(source)] as const;
}

export function useReadVisible(active = true) {
  const focused = useSyncExternalStore(subscribeToFocus, isFocused);
  const ready = useContext(QueryIdentityReady);
  return active && focused && ready;
}

export function useCancelInactiveQuery(queryKey: readonly unknown[], enabled: boolean) {
  const client = useQueryClient();
  const queryHash = hashKey(queryKey);
  useEffect(() => {
    if (enabled) return;
    void client.cancelQueries({
      predicate: (candidate) => candidate.queryHash === queryHash && !candidate.isActive(),
    });
  }, [client, enabled, queryHash]);
}

export function useDomainQuery<Value>(
  domain: 'operator' | 'usage',
  source: object,
  key: readonly unknown[],
  read: (signal: AbortSignal) => Promise<Value>,
  options: Omit<UseQueryOptions<Value>, 'queryKey' | 'queryFn' | 'enabled'> & {
    enabled?: boolean;
  } = {},
) {
  const scope = useReadScope(domain, source);
  const ready = useContext(QueryIdentityReady);
  const queryKey = [...scope, ...key];
  const enabled = ready && options.enabled !== false;
  const query = useQuery({
    ...options,
    queryKey,
    queryFn: ({ signal }) => read(signal),
    enabled,
  });
  useCancelInactiveQuery(queryKey, enabled);
  return {
    isFetching: query.isFetching,
    isPending: query.isPending,
    isError: query.isError,
    isSuccess: query.isSuccess,
    refetch: query.refetch,
    errorUpdatedAt: query.errorUpdatedAt,
    data: ready ? query.data : undefined,
    error: ready ? query.error : null,
    queryKey,
  };
}
