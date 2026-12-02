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
import { QueryIdentity, runQueryRead } from './queryIdentity';

const sources = new WeakMap<object, number>();
let nextSource = 0;
export const subscribeToDocumentFocus = (changed: () => void) => focusManager.subscribe(changed);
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
  const { epoch } = useContext(QueryIdentity);
  return [
    owner.principal ?? subject ?? null,
    domain,
    epoch,
    owner.cacheKey,
    sourceKey(source),
  ] as const;
}

export function useReadVisible(active = true) {
  const focused = useSyncExternalStore(subscribeToDocumentFocus, isFocused);
  const authority = useContext(QueryIdentity);
  return active && focused && authority.ready;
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
  const authority = useContext(QueryIdentity);
  const queryKey = [...scope, ...key];
  const enabled = authority.ready && options.enabled !== false;
  // Callers supply semantic keys, and the scope includes the authorization epoch.
  // eslint-disable-next-line @tanstack/query/exhaustive-deps
  const query = useQuery({
    ...options,
    queryKey,
    queryFn: ({ signal }) => runQueryRead(authority, signal, read),
    enabled,
  });
  useCancelInactiveQuery(queryKey, enabled);
  return {
    isPending: query.isPending,
    isFetching: query.isFetching,
    isSuccess: query.isSuccess,
    isError: query.isError,
    errorUpdateCount: query.errorUpdateCount,
    errorUpdatedAt: query.errorUpdatedAt,
    refetch: query.refetch,
    data: authority.ready ? query.data : undefined,
    error: authority.ready ? query.error : null,
    queryKey,
    authority,
  };
}
