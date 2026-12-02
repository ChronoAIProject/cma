import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import type { MetricsClient, Selection } from '../usage/metrics/model';
import { startReportLoad } from './reportLoad';
import {
  allowReportRetry,
  abortWhenIdle,
  bindCacheOwner,
  entryFor,
  nearestCommittedReport,
  reportKey,
  retainVisible,
} from './reportCache';
import {
  UsageReportOwnerContext,
  anonymousReportOwner,
  type UsageReportOwner,
} from '../usage/metrics/reportOwner';

import { useDomainQuery, useReadVisible } from './readScope';

export { useReadVisible as useUsageVisible } from './readScope';

/** Warm the exact default filter key before the Operations tab is painted. */
export function prefetchUsageReport(
  api: MetricsClient,
  selection: Selection,
  admin: boolean,
  owner: UsageReportOwner = anonymousReportOwner,
) {
  if (typeof document !== 'undefined' && document.visibilityState === 'hidden') return () => {};
  const scope = owner;
  bindCacheOwner(api, scope.cacheKey);
  const key = reportKey(selection, admin, scope.cacheKey);
  const entry = entryFor(api, key, scope.cacheKey);
  if (
    entry.report &&
    Date.now() - entry.completedAt < 60000 &&
    !entry.stale &&
    !entry.latestPending
  )
    return () => {};
  return startReportLoad(
    api,
    selection,
    admin,
    scope.cacheKey,
    entry,
    true,
    false,
    scope.principal,
  );
}

/** One snapshot for summary, charts, pages and detail; opening never changes a workload. */
export function useUsageReport(
  api: MetricsClient,
  selection: Selection,
  admin: boolean,
  active = true,
  owner?: UsageReportOwner,
  forceOnMount = false,
  measured = false,
  initialEnabled = false,
) {
  const visible = useReadVisible(active);
  const forceRefresh = useRef(false);
  const [, redraw] = useState(0);
  // Sorting only changes a page of the existing report.
  const inheritedOwner = useContext(UsageReportOwnerContext);
  const scope = owner ?? inheritedOwner;
  const key = useMemo(
    () => reportKey(selection, admin, scope.cacheKey),
    [selection, admin, scope.cacheKey],
  );
  const entry = entryFor(api, key, scope.cacheKey);
  useEffect(() => {
    bindCacheOwner(api, scope.cacheKey);
  }, [api, scope.cacheKey]);

  useEffect(() => {
    const listener = () => redraw((value) => value + 1);
    entry.listeners.add(listener);
    return () => {
      entry.listeners.delete(listener);
      abortWhenIdle(entry);
    };
  }, [entry]);

  useEffect(() => {
    if (!visible) return;
    return retainVisible(entry);
  }, [entry, visible]);

  const read = useDomainQuery(
    'usage',
    api,
    ['report', key, measured, initialEnabled],
    async (signal) => {
      const requested = forceRefresh.current;
      forceRefresh.current = false;
      const recentlyCompleted =
        entry.report !== undefined &&
        !entry.stale &&
        !entry.latestPending &&
        Date.now() - entry.completedAt < 60_000;
      if (
        entry.authorityBlocked ||
        entry.stopped ||
        (recentlyCompleted && !forceOnMount && !requested)
      )
        return entry.settledCount;
      const release = startReportLoad(
        api,
        selection,
        admin,
        scope.cacheKey,
        entry,
        false,
        requested,
        scope.principal,
        false,
        measured,
        initialEnabled,
      );
      signal.addEventListener('abort', release, { once: true });
      try {
        await entry.inFlight;
      } catch (error) {
        // The report loader publishes classified failures and progress to all observers.
        if (signal.aborted) signal.throwIfAborted();
        if (entry.error === undefined && !entry.stopped && !entry.authorityBlocked) throw error;
      } finally {
        signal.removeEventListener('abort', release);
        release();
      }
      return entry.settledCount;
    },
    {
      enabled: visible,
      retry: false,
      staleTime: 0,
      refetchInterval: () =>
        entry.authorityBlocked || entry.stopped || entry.inFlight
          ? false
          : Math.max(1, entry.lastStarted + 60_000 - Date.now()),
      refetchIntervalInBackground: false,
    },
  );
  const refresh = () => {
    if (!visible || entry.inFlight || Date.now() < entry.retryAt) return false;
    allowReportRetry(entry);
    forceRefresh.current = true;
    void read.refetch();
    return true;
  };

  const report = entry.report;
  const busy = visible && !report && (entry.inFlight !== undefined || !entry.attempted);
  return {
    report,
    fallback:
      !report && !entry.authorityBlocked
        ? nearestCommittedReport(api, selection, admin, scope.cacheKey)
        : undefined,
    startedAt: entry.observationStartedAt,
    nextCheckAt: Math.max(entry.pollAt, entry.retryAt),
    retrying: entry.retrying,
    stopped: entry.stopped,
    generatedAt: entry.generatedAt,
    pending: entry.pending,
    initial: entry.initial,
    initialProjection: entry.initialProjection,
    refreshing: entry.refreshing,
    stale: Boolean(report && (entry.stale || entry.refreshing)),
    error: entry.error,
    busy,
    inFlight: entry.inFlight !== undefined,
    settledCount: entry.settledCount,
    refresh,
  };
}
