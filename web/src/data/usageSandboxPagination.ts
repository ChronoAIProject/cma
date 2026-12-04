import { useState } from 'react';
import type { UsageMetricPage, UsageMetricSort } from '@cma/client';
import type { MetricsClient } from '../usage/metrics/model';
import type { useUsageSandboxPage } from './usageMembers';

export function useUsageSandboxPagination(
  api: MetricsClient,
  reportId: string,
  options: { sort: UsageMetricSort; order: 'asc' | 'desc' },
  initialPage?: UsageMetricPage,
) {
  const key = `${options.sort}:${options.order}`;
  const [stored, setPaging] = useState({
    api,
    key,
    reportId,
    page: 1,
    cursors: [undefined] as readonly (string | undefined)[],
  });
  let paging = stored;
  if (paging.api !== api || paging.key !== key) {
    paging = { api, key, reportId, page: 1, cursors: [undefined] };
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
      const fetched = useInitialPage ? initialPage : records.data;
      const restoring = paging.cursors.length < paging.page;
      const next = fetched?.next;
      const canAdvance = Boolean(next && !paging.cursors.includes(next));
      if (restoring && fetched) {
        if (canAdvance) {
          setPaging({ ...paging, cursors: [...paging.cursors, next!] });
        } else {
          setPaging({ ...paging, page: paging.cursors.length });
        }
      }
      return {
        ...records,
        data: restoring ? undefined : fetched,
        loading: (restoring && !records.error) || (records.loading && !fetched),
        page: paging.page,
        previous:
          !restoring && !records.loading && paging.page > 1
            ? () =>
                setPaging({
                  ...paging,
                  page: paging.page - 1,
                  cursors: paging.cursors.slice(0, -1),
                })
            : undefined,
        next:
          !restoring && !records.loading && canAdvance
            ? () =>
                setPaging({
                  ...paging,
                  page: paging.page + 1,
                  cursors: [...paging.cursors, next!],
                })
            : undefined,
      };
    },
  };
}
