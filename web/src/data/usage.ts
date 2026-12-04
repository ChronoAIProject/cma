import { useContext, useEffect, useId, useState } from 'react';
import type { Cma, UsageReceipt } from '@cma/client';
import { useInfiniteQuery, useQueryClient } from '@tanstack/react-query';
import { invalidatesUsageReport, metricsFailure } from '../usage/metrics/failure';
import type { Metric, MetricsClient } from '../usage/metrics/model';
import { usageRequest } from '../usage/metrics/request';
import { QueryIdentity, runQueryRead } from './queryIdentity';
import { retryUsageRead } from './retry';
import { useCancelInactiveQuery, useDomainQuery, useReadScope, useReadVisible } from './readScope';

export type QuotaReader = Pick<Cma['accountQuotas'], 'read'>;
export type ReadMeasuredUsage = (options: { readonly signal: AbortSignal }) => Promise<boolean>;

export function useAccountQuota(api: QuotaReader) {
  return useDomainQuery('usage', api, ['quota'], (signal) => api.read({ signal }), {
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: false,
  });
}

export function useUsageHistory(api: Pick<Cma['usage'], 'events'>, id: string, cursor?: string) {
  return useDomainQuery(
    'usage',
    api,
    ['history', id, cursor ?? null],
    (signal) => api.events(id, { cursor, limit: 50, signal }),
    { retry: false, gcTime: 0, refetchOnWindowFocus: false },
  );
}

export function usageSettingsChanged(): void {
  window.dispatchEvent(new Event('cma:usage-settings'));
}

const unavailableMeasurement: ReadMeasuredUsage = async () => false;

export function useMeasuredUsage(read: ReadMeasuredUsage | undefined, active = true) {
  const observer = useId();
  const visible = useReadVisible(active);
  const [observation, setObservation] = useState({ visible, revision: 0 });
  // A reopened view needs a new confirmation. Polling within this observation can retain it.
  if (observation.visible !== visible)
    setObservation({ visible, revision: observation.revision + 1 });
  const source = read ?? unavailableMeasurement;
  const query = useDomainQuery(
    'usage',
    source,
    ['measured-enabled', observer, observation.revision],
    (signal) => source({ signal }),
    { enabled: visible && read !== undefined, retry: false, gcTime: 0, refetchInterval: 60_000 },
  );
  useEffect(() => {
    if (!active || !read) return;
    const changed = () =>
      setObservation((current) => ({ ...current, revision: current.revision + 1 }));
    window.addEventListener('cma:usage-settings', changed);
    return () => window.removeEventListener('cma:usage-settings', changed);
  }, [active, read]);
  return visible && query.isSuccess && query.data === true;
}

export function useOwnerAllocations(
  api: MetricsClient,
  reportId: string,
  metric: Metric,
  active: boolean,
) {
  const scope = useReadScope('usage', api);
  const authority = useContext(QueryIdentity);
  const cache = useQueryClient();
  const queryKey = [...scope, 'owner-allocations', reportId, metric];
  // The scope includes the API source and authorization epoch, with pages keyed by cursor.
  // eslint-disable-next-line @tanstack/query/exhaustive-deps
  const query = useInfiniteQuery({
    queryKey,
    queryFn: async ({ pageParam, queryKey: activeKey, signal }) => {
      const page = await runQueryRead(authority, signal, (signal) =>
        usageRequest(api, signal, (signal) =>
          api.ownerAllocations(reportId, { metric, limit: 200, cursor: pageParam, signal }),
        ),
      );
      const previous =
        pageParam === undefined
          ? undefined
          : cache.getQueryData<{
              pages: (typeof page)[];
              pageParams: (string | undefined)[];
            }>(activeKey);
      // An existing cursor is being revalidated, so only compare preceding pages.
      const existing = previous?.pageParams.indexOf(pageParam) ?? -1;
      const preceding = existing === -1 ? previous?.pages : previous?.pages.slice(0, existing);
      const seen = new Set(preceding?.flatMap((part) => part.items.map((item) => item.subject)));
      if (
        (page.next && page.next === pageParam) ||
        page.items.some((item) => seen.has(item.subject))
      )
        throw new Error('Invalid owner allocation continuation');
      return page;
    },
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page) => page.next ?? undefined,
    enabled: active && authority.ready,
    retry: false,
    staleTime: Infinity,
    refetchOnMount: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  useCancelInactiveQuery(queryKey, active && authority.ready);
  const error = !authority.ready || query.error === null ? undefined : metricsFailure(query.error);
  const data = authority.ready && !invalidatesUsageReport(error) ? query.data : undefined;
  const pages = data?.pages ?? [];
  const end = pages.at(-1);
  const loadMore = () => {
    if (
      !active ||
      !authority.canRead() ||
      query.isFetching ||
      invalidatesUsageReport(error) ||
      (error?.retryAt ?? 0) > Date.now()
    )
      return;
    if (!end) void query.refetch();
    else if (query.hasNextPage) void query.fetchNextPage({ cancelRefetch: false });
  };
  return {
    items: pages.flatMap((page) => page.items),
    total: end === undefined ? undefined : Number(end.total_count),
    next: end?.next,
    error,
    pending: active && query.isFetching,
    loadMore,
    retry: loadMore,
  };
}

export function useReceiptDownload(
  api: Pick<MetricsClient, 'receipt'>,
  sandbox: string,
  receipt: UsageReceipt,
) {
  const authority = useContext(QueryIdentity);
  const query = useDomainQuery(
    'usage',
    api,
    [
      'receipt-download',
      sandbox,
      receipt.from_ms,
      receipt.revision,
      receipt.evidence_id,
      receipt.evidence_sha256,
    ],
    async (signal) =>
      (await api.receipt?.(sandbox, {
        atMs: receipt.from_ms,
        revision: receipt.revision,
        expectedEvidence: receipt,
        signal,
      })) ?? null,
    { enabled: false, retry: false, gcTime: 0 },
  );
  return {
    pending: query.isFetching,
    fetch: async () => {
      if (!authority.canRead() || query.isFetching) return undefined;
      const result = await query.refetch({ throwOnError: true });
      return authority.canRead() && result.isSuccess ? result.data : undefined;
    },
  };
}

/** A report member has its own identity and cannot retain a denied response. */
export function useUsageRead<Value>(
  key: readonly unknown[],
  load: (signal: AbortSignal) => Promise<Value>,
  active: boolean,
  source: object,
  retention?: 'refresh' | 'selection' | 'report-refresh',
  initialData?: Value,
) {
  const visible = useReadVisible(active);
  const memberKey = [...useReadScope('usage', source), 'member', ...key];
  const query = useDomainQuery(
    'usage',
    source,
    ['member', ...key],
    (signal) => retryUsageRead(source, signal, load),
    {
      enabled: visible,
      retry: false,
      gcTime: 0,
      initialData,
      staleTime: retention === 'selection' ? Infinity : 0,
      placeholderData:
        retention === 'report-refresh'
          ? (previous, previousQuery) => {
              // A report replacement may carry the same member. The last key
              // segment is its report ID, while the rest binds its authority.
              const previousKey = previousQuery?.queryKey;
              return previousKey?.length === memberKey.length &&
                memberKey.slice(0, -1).every((part, index) => previousKey[index] === part)
                ? previous
                : undefined;
            }
          : undefined,
    },
  );
  const data =
    query.error === null && (retention !== undefined || !query.isFetching) ? query.data : undefined;
  return {
    data,
    error:
      active && !query.isFetching && query.error !== null ? metricsFailure(query.error) : undefined,
    loading: active && !query.isError && data === undefined,
    revalidating: active && data !== undefined && query.isFetching,
    retry: () => {
      if (visible) void query.refetch();
    },
  };
}
