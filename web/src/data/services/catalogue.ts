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

interface CatalogueObservation<T> {
  readonly scope: string;
  readonly value?: Page<T>;
  readonly valueRevision: number;
  readonly failure?: {
    readonly cause: Error;
    readonly request: number;
    readonly updatedAt: number;
  };
  readonly errorRevision: number;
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
    // A freshly settled page is evidence even when its contents are identical.
    structuralSharing: false,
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
  const [retained, setRetained] = useState<CatalogueObservation<T>>({
    scope,
    valueRevision: 0,
    errorRevision: 0,
  });
  const inScope = ready && retained.scope === scope;
  if (!inScope) {
    if (retained.scope !== scope || retained.value || retained.failure) {
      setRetained({
        scope,
        valueRevision: retained.valueRevision,
        errorRevision: retained.errorRevision,
      });
    }
  } else if (!query.isFetching) {
    if (
      query.error &&
      (retained.failure?.cause !== query.error ||
        retained.failure.request !== revision ||
        retained.failure.updatedAt !== query.errorUpdatedAt)
    ) {
      setRetained({
        ...retained,
        value: denial === undefined ? retained.value : undefined,
        failure: { cause: query.error, request: revision, updatedAt: query.errorUpdatedAt },
        errorRevision: retained.errorRevision + 1,
      });
    } else if (query.isSuccess && observed && observed !== retained.value) {
      setRetained({
        scope,
        value: observed,
        valueRevision: retained.valueRevision + 1,
        errorRevision: retained.errorRevision,
      });
    }
  }
  return {
    value: inScope && denial === undefined ? retained.value : undefined,
    // The portal hides the mounted workspace while identity is checked. A denial clears the workspace.
    withdrawn: denial !== undefined,
    valueRevision: retained.valueRevision,
    error: inScope ? retained.failure?.cause.message : undefined,
    errorRevision: retained.errorRevision,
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
