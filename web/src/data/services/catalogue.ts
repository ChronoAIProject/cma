import { useInfiniteQuery } from '@tanstack/react-query';
import { useContext, useEffect, useId, useMemo, useState } from 'react';
import {
  serviceRequest,
  type Denied,
  type Service,
  type ServiceSession,
} from '../../services/client';
import { QueryIdentityReady } from '../queryIdentity';
import { isServiceDenial } from './adapter';
import { serviceKeys } from './keys';

export interface Page<T> {
  items: T[];
  next_cursor: string | null;
}

export function useServiceCatalogue<T>(
  service: Service,
  path: string,
  session: ServiceSession,
  denied: Denied,
) {
  const instance = useId();
  const ready = useContext(QueryIdentityReady);
  const [revision, setRevision] = useState(0);
  const queryKey = serviceKeys.catalogue(service, session, path, instance, revision);
  const scope = JSON.stringify(queryKey.slice(0, -1));
  const query = useInfiniteQuery({
    queryKey,
    enabled: ready,
    queryFn: ({ signal, pageParam }) =>
      serviceRequest<Page<T>>(
        service,
        `${path}${pageParam ? `${path.includes('?') ? '&' : '?'}after=${encodeURIComponent(pageParam)}` : ''}`,
        { signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]) },
      ),
    initialPageParam: '',
    getNextPageParam: (last) => last.next_cursor ?? undefined,
    gcTime: 0,
    staleTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  const denial = isServiceDenial(query.error) ? query.error.status : undefined;
  useEffect(() => {
    if (ready && denial !== undefined) denied(denial);
  }, [denial, denied, ready]);

  const pages = ready && denial === undefined ? query.data?.pages : undefined;
  const observed = useMemo(() => {
    const last = pages?.at(-1);
    return last && pages
      ? { items: pages.flatMap((page) => page.items), next_cursor: last.next_cursor }
      : undefined;
  }, [pages]);
  const valueRevision = query.dataUpdatedAt + revision;
  const [retained, setRetained] = useState<{
    scope: string;
    value?: Page<T>;
    valueRevision?: number;
  }>({ scope });
  if (retained.scope !== scope || !ready || denial !== undefined) {
    if (retained.scope !== scope || retained.value) setRetained({ scope });
  } else if (
    observed &&
    (observed !== retained.value || valueRevision !== retained.valueRevision)
  ) {
    setRetained({ scope, value: observed, valueRevision });
  }
  const value =
    ready && denial === undefined
      ? (observed ?? (retained.scope === scope ? retained.value : undefined))
      : undefined;
  return {
    value,
    valueRevision: observed ? valueRevision : retained.valueRevision,
    errorRevision: query.errorUpdatedAt + revision,
    withdrawn: !ready || denial !== undefined,
    error: query.error?.message,
    busy: !ready || query.isPending || query.isFetching,
    refresh: () => setRevision((current) => current + 1),
    firstPage: (pages?.length ?? 0) <= 1,
    more: () => {
      if (ready && query.hasNextPage && !query.isFetching) {
        void query.fetchNextPage({ cancelRefetch: false });
      }
    },
  };
}
