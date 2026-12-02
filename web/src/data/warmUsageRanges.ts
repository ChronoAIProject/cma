import { useContext, useEffect } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { MetricsClient, Selection } from '../usage/metrics/model';
import type { LatestMetricsClient } from '../usage/metrics/latest';
import type { UsageReportOwner } from '../usage/metrics/reportOwner';
import { bindCacheOwner, entryFor, notify, reportKey } from './reportCache';
import { QueryIdentity } from './queryIdentity';
import { startReportLoad } from './reportLoad';
import { viewUnavailable } from '../usage/metrics/viewCapability';

/** Two one-shot admissions, not hidden poll loops. Selected work retains priority. */
export function useWarmUsageRanges(
  api: MetricsClient,
  selection: Selection,
  admin: boolean,
  owner: UsageReportOwner,
  active: boolean,
  dailyPreviewOnly = false,
) {
  const authority = useContext(QueryIdentity);
  const client = useQueryClient();
  useEffect(() => {
    if (
      !authority.canRead() ||
      !active ||
      !(api as LatestMetricsClient).latest ||
      selection.range === 'custom'
    )
      return;
    let cancelled = false;
    let release: (() => void) | undefined;
    bindCacheOwner(api, owner.cacheKey);
    const selected = entryFor(api, reportKey(selection, admin, owner.cacheKey), owner.cacheKey);
    void (async () => {
      // A direct long-range entry can use the server's already warmed daily
      // snapshot even when this browser has no committed local report yet.
      const ranges = dailyPreviewOnly
        ? (['24h'] as const)
        : selection.range === '7d' || selection.range === '30d'
          ? (['24h', '7d', '30d'] as const)
          : (['7d', '30d'] as const);
      for (const range of ranges) {
        if (
          cancelled ||
          !authority.canRead() ||
          document.visibilityState === 'hidden' ||
          viewUnavailable(api, owner.cacheKey, admin, 'latest')
        )
          return;
        if (range === selection.range) continue;
        const wanted = { ...selection, range };
        const entry = entryFor(api, reportKey(wanted, admin, owner.cacheKey), owner.cacheKey);
        // A recent attempt includes admission. Reopening must not admit again
        // merely because a background report has not completed yet.
        if (
          entry.inFlight ||
          entry.authorityBlocked ||
          entry.stopped ||
          entry.retryAt > Date.now() ||
          (entry.attempted && Date.now() - entry.lastStarted < 300_000)
        )
          continue;
        release = startReportLoad(
          client,
          api,
          wanted,
          admin,
          owner.cacheKey,
          entry,
          true,
          false,
          owner.principal,
          true,
          false,
          false,
          authority.sessionSignal,
        );
        try {
          await entry.inFlight;
        } catch {
          // The report loader records/refuses the failure. Stop this optional
          // warming sequence instead of causing more admissions under pressure.
          return;
        } finally {
          release();
          release = undefined;
        }
        if (!cancelled && authority.canRead()) notify(selected);
      }
    })();
    return () => {
      cancelled = true;
      release?.();
    };
  }, [authority, client, api, selection, admin, owner, active, dailyPreviewOnly]);
}
