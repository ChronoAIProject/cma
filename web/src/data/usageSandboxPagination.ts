import { useCallback, useContext, useEffect, useState, useSyncExternalStore } from 'react';
import type { UsageMetricPage, UsageMetricSort } from '@cma/client';
import { invalidatesUsageReport } from '../usage/metrics/failure';
import type { MetricsClient } from '../usage/metrics/model';
import { QueryIdentity } from './queryIdentity';
import type { useUsageSandboxPage } from './usageMembers';

export interface UsageInventoryScope {
  readonly key: string;
  readonly expiresAt: number;
}

interface RenderedPage extends UsageInventoryScope {
  readonly api: MetricsClient;
  readonly ordering: string;
  readonly logicalPage: number;
  readonly data: UsageMetricPage;
}

export function useUsageSandboxPagination(
  api: MetricsClient,
  reportId: string,
  options: { sort: UsageMetricSort; order: 'asc' | 'desc' },
  initialPage?: UsageMetricPage,
  scope?: UsageInventoryScope,
) {
  const authority = useContext(QueryIdentity);
  const signal = authority.sessionSignal;
  const subscribe = useCallback(
    (notify: () => void) => {
      signal?.addEventListener('abort', notify);
      return () => signal?.removeEventListener('abort', notify);
    },
    [signal],
  );
  const authorized = useSyncExternalStore(subscribe, () => authority.ready && !signal?.aborted);
  const [rendered, setRendered] = useState<RenderedPage>();
  useEffect(() => {
    if (!rendered) return;
    const duration = Math.max(0, rendered.expiresAt - Date.now());
    const timeout = setTimeout(
      () => setRendered((page) => (page === rendered ? undefined : page)),
      duration,
    );
    return () => clearTimeout(timeout);
  }, [rendered]);
  const key = `${options.sort}:${options.order}`;
  const scopeKey = scope?.key;
  const [stored, setPaging] = useState({
    api,
    key,
    scopeKey,
    reportId,
    page: 1,
    cursors: [undefined] as readonly (string | undefined)[],
  });
  let paging = stored;
  if (paging.api !== api || paging.key !== key || paging.scopeKey !== scopeKey) {
    paging = { api, key, scopeKey, reportId, page: 1, cursors: [undefined] };
  } else if (paging.reportId !== reportId) {
    // Cursors are signed for one report. Retain the page number and rebuild its path.
    paging = { ...paging, reportId, cursors: [undefined] };
  }
  if (paging !== stored) setPaging(paging);
  const cursor = paging.cursors.at(-1);
  const useInitialPage =
    cursor === undefined && initialPage !== undefined && initialPage.report_id === reportId;
  return {
    cursor,
    useInitialPage,
    resolvePage(records: ReturnType<typeof useUsageSandboxPage>) {
      const usable = authorized && !invalidatesUsageReport(records.error);
      const fetched = usable ? (useInitialPage ? initialPage : records.data) : undefined;
      const restoring = paging.cursors.length < paging.page;
      const next = fetched?.next;
      const nextCursor = next && !paging.cursors.includes(next) ? next : undefined;
      if (restoring && fetched) {
        if (nextCursor) {
          setPaging({ ...paging, cursors: [...paging.cursors, nextCursor] });
        } else {
          setPaging({ ...paging, page: paging.cursors.length });
        }
      }
      const data = restoring ? undefined : fetched;
      const now = Date.now();
      const retained =
        usable &&
        scope !== undefined &&
        scope.expiresAt > now &&
        rendered?.api === api &&
        rendered.key === scope.key &&
        rendered.ordering === key &&
        rendered.logicalPage === paging.page &&
        rendered.expiresAt > now;
      if (data?.report_id === reportId && scope && scope.expiresAt > now) {
        if (!retained || rendered.data !== data || rendered.expiresAt !== scope.expiresAt) {
          setRendered({ ...scope, api, ordering: key, logicalPage: paging.page, data });
        }
      } else if (rendered && !retained) {
        setRendered(undefined);
      }
      const retainedPage =
        data === undefined && retained && rendered.data.report_id !== reportId
          ? rendered.data
          : undefined;
      return {
        ...records,
        data,
        displayPage: data ?? retainedPage,
        retaining: retainedPage !== undefined,
        loading: (restoring && !records.error) || (records.loading && !fetched),
        page: paging.page,
        previous:
          data && !records.revalidating && paging.page > 1
            ? () =>
                setPaging({
                  ...paging,
                  page: paging.page - 1,
                  cursors: paging.cursors.slice(0, -1),
                })
            : undefined,
        next:
          data && !records.revalidating && nextCursor
            ? () =>
                setPaging({
                  ...paging,
                  page: paging.page + 1,
                  cursors: [...paging.cursors, nextCursor],
                })
            : undefined,
      };
    },
  };
}
