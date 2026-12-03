import {
  ApiError,
  ProtocolError,
  type UsageInitialData,
  type UsageInitialProjection,
  type UsageInitialView,
  type UsageMetricReport,
} from '@cma/client';
import type { LatestUsageMetricView } from '../usage/metrics/latest';
import { jitteredRetryDelay } from '../usage/metrics/request';
import { notify, type ReportEntry } from './reportCache';

export function validateReport(
  report: UsageMetricReport,
  principal: string | undefined,
  admin: boolean,
) {
  if (
    report.scope.admin !== admin ||
    (principal !== undefined && report.scope.principal !== principal)
  )
    throw new ApiError(403, 'Report authority mismatch');
}
export function commitLatest(
  entry: ReportEntry,
  view: LatestUsageMetricView,
  principal: string | undefined,
  admin: boolean,
) {
  if (view.report.status !== 'ready' || !view.report.summary) throw new Error('Report failed');
  validateReport(view.report, principal, admin);
  entry.report = view.report;
  entry.initial = undefined;
  entry.initialProjection = undefined;
  entry.initialPending = false;
  entry.generatedAt = view.generated_at ?? undefined;
  entry.stale = view.stale || view.refresh.state !== 'idle';
  entry.latestPending = view.refresh.state === 'pending';
  entry.refreshReportId = view.refresh.report_id ?? undefined;
  if (!entry.latestPending) entry.pollAt = 0;
  entry.pending = undefined;
  entry.error = undefined;
  entry.retryAt = 0;
  entry.completedAt = Date.now();
  if (view.refresh.state !== 'pending') entry.observationStartedAt = 0;
  notify(entry);
}
export function commitInitial(
  entry: ReportEntry,
  report: UsageMetricReport,
  initial: UsageInitialData | undefined,
  projection: UsageInitialProjection,
  principal: string | undefined,
  admin: boolean,
  view?: UsageInitialView['view'],
) {
  if (report.status !== 'ready' || !report.summary || !initial)
    throw new ProtocolError('Initial report is incomplete');
  validateReport(report, principal, admin);
  entry.report = report;
  entry.initial = initial;
  entry.initialProjection = projection;
  entry.initialPending = view?.refresh.state === 'pending';
  entry.generatedAt = view?.generated_at == null ? undefined : Number(view.generated_at);
  entry.stale = Boolean(view && (view.stale || view.refresh.state !== 'idle'));
  entry.latestPending = entry.initialPending;
  entry.refreshReportId = view?.refresh.report_id ?? undefined;
  entry.pending = undefined;
  entry.pollAt =
    view && view.refresh.state !== 'idle'
      ? Date.now() + jitteredRetryDelay(Number(view.refresh.retry_after_seconds) * 1000)
      : 0;
  entry.error = undefined;
  entry.retryAt = 0;
  entry.completedAt = Date.now();
  if (!entry.initialPending) entry.observationStartedAt = 0;
  notify(entry);
}

export function commitLegacy(
  entry: ReportEntry,
  report: UsageMetricReport,
  principal: string | undefined,
  admin: boolean,
) {
  if (report.status !== 'ready' || !report.summary) throw new Error('Report failed');
  validateReport(report, principal, admin);
  entry.report = report;
  entry.initial = undefined;
  entry.initialProjection = undefined;
  entry.initialPending = false;
  entry.generatedAt = undefined;
  entry.latestPending = false;
  entry.refreshReportId = undefined;
  entry.pollAt = 0;
  entry.stale = false;
  entry.pending = undefined;
  entry.error = undefined;
  entry.retryAt = 0;
  entry.completedAt = Date.now();
  entry.observationStartedAt = 0;
  notify(entry);
}
