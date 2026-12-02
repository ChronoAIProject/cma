import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import type { Cma, UsageMetricRow } from '@cma/client';
import { Button } from '../../ui/Button';
import { useEscapeDismiss } from '../../ui/plate';
import { UsageIdentity } from './UsageIdentity';
import { Badge } from '../../ui/Badge';
import { UsageHistory } from '../UsageHistory';
import { UsageReceiptPanel } from './UsageReceiptPanel';
import { MetricChart } from './MetricChart';
import { AllocatedCapacity, AllocatedPeriod, MetricReading } from './MetricSummary';
import { MetricsNotice } from './MetricsNotice';
import { usageRowStatusPresentation } from './lifecyclePresentation';
import { useUsageRead } from './useReport';
import { metricLabels, type MetricsClient } from './model';
import { invalidatesUsageReport, type MetricsFailure } from './failure';
import { sandboxRowIdentity } from './sandboxRowIdentity';

export function MetricDetail({
  api,
  history,
  reportId,
  sandboxId,
  receiptAtMs,
  active,
  admin,
  measured,
  reportStale = false,
  onClose,
  onOwner,
  onFailure,
  actions,
}: {
  readonly api: MetricsClient;
  readonly history: Pick<Cma['usage'], 'events'>;
  readonly reportId: string;
  readonly sandboxId: string;
  readonly receiptAtMs?: number;
  readonly active: boolean;
  readonly admin: boolean;
  readonly measured: boolean;
  readonly reportStale?: boolean;
  readonly onClose: () => void;
  readonly onOwner?: (owner: string) => void;
  readonly onFailure: (failure: MetricsFailure) => void;
  readonly actions?: (row: UsageMetricRow, identity?: string, revalidating?: boolean) => ReactNode;
}) {
  const [showHistory, setShowHistory] = useState(false);
  const historyToggle = useRef<HTMLButtonElement>(null);
  const sectionRef = useRef<HTMLElement>(null);
  const focusedOnMount = useRef(false);
  const historyExpanded = showHistory && active;
  useEscapeDismiss(sectionRef, onClose, active);
  useEffect(() => {
    if (!active || focusedOnMount.current) return;
    focusedOnMount.current = true;
    sectionRef.current
      ?.querySelector<HTMLButtonElement>('[data-usage-detail-close]')
      ?.focus({ preventScroll: true });
  }, [active]);
  function closeHistory() {
    historyToggle.current?.focus();
    setShowHistory(false);
  }
  const load = useCallback(
    async (signal: AbortSignal) => {
      const [row, ...series] = await Promise.all([
        api.sandbox(reportId, sandboxId, { signal }),
        ...(measured ? (['cpu', 'memory', 'disk'] as const) : []).map((metric) =>
          api.series(reportId, { metric, group_by: 'sandbox', series_id: sandboxId, signal }),
        ),
      ]);
      return { row, series };
    },
    [api, reportId, sandboxId, measured],
  );
  // Keep the mounted detail interactive while the same selection is revalidated.
  const detail = useUsageRead(load, active, api, measured ? 'measured' : 'allocated');
  useEffect(() => {
    if (detail.error && invalidatesUsageReport(detail.error)) onFailure(detail.error);
  }, [detail.error, onFailure]);
  const statusPresentation = detail.data
    ? usageRowStatusPresentation(detail.data.row, {
        reportStale: reportStale || detail.revalidating,
      })
    : undefined;
  return (
    <section ref={sectionRef} className="usage-metric-detail" aria-label="Sandbox usage details">
      <h2>{detail.data?.row.name ?? sandboxId}</h2>
      <Button variant="outline" size="sm" data-usage-detail-close="true" onClick={onClose}>
        Close usage details
      </Button>
      <MetricsNotice failure={detail.error} onRetry={detail.retry} />
      {detail.loading && <p role="status">Loading Sandbox usage details…</p>}
      {detail.data && statusPresentation && (
        <>
          <div className="usage-detail-identity">
            <Badge tone={statusPresentation.tone} wrap>
              {statusPresentation.label}
            </Badge>
            <UsageIdentity value={detail.data.row.sandbox_id} label="Sandbox ID" />
            {detail.data.row.runtime_version && (
              <UsageIdentity value={detail.data.row.runtime_version} label="runtime image" />
            )}
          </div>
          {statusPresentation.detailNotice && (
            <p className="usage-metric-coverage" data-usage-status-notice="true">
              {statusPresentation.detailNotice}
            </p>
          )}
          {detail.data.row.shared_sandbox_usage && (
            <p>Shared Sandbox usage: multiple Agents share these CPU, memory and disk resources.</p>
          )}
          {admin && (
            <Button size="sm" onClick={() => onOwner?.(detail.data!.row.owner.subject)}>
              View this owner's usage
            </Button>
          )}
          {actions?.(detail.data.row, sandboxRowIdentity(detail.data.row), detail.revalidating)}
          {measured ? (
            <div className="usage-metric-cards">
              {(['cpu', 'memory', 'disk'] as const).map((metric) => (
                <section key={metric} aria-label={metricLabels[metric]}>
                  <h3>{metricLabels[metric]}</h3>
                  <MetricReading
                    metric={metric}
                    reading={detail.data!.row.measured[metric]}
                    capacity={
                      detail.data!.row.allocation[
                        metric === 'cpu'
                          ? 'cpu_cores'
                          : metric === 'memory'
                            ? 'memory_bytes'
                            : 'disk_bytes'
                      ]
                    }
                  />
                </section>
              ))}
            </div>
          ) : (
            <AllocatedCapacity value={detail.data.row.allocation} />
          )}
          <AllocatedPeriod value={detail.data.row.allocated_period} />
          {api.receipt && receiptAtMs !== undefined && (
            <UsageReceiptPanel api={api} sandbox={sandboxId} atMs={receiptAtMs} active={active} />
          )}
          {detail.data.series.map((series) => (
            <MetricChart
              key={series.metric}
              series={series}
              capacity={
                detail.data!.row.allocation[
                  series.metric === 'cpu'
                    ? 'cpu_cores'
                    : series.metric === 'memory'
                      ? 'memory_bytes'
                      : 'disk_bytes'
                ]
              }
            />
          ))}
          <Button
            ref={historyToggle}
            size="sm"
            aria-expanded={historyExpanded}
            onClick={() => setShowHistory((value) => !value)}
          >
            Lifecycle history
          </Button>
          {historyExpanded && (
            <UsageHistory client={history} id={sandboxId} onClose={closeHistory} />
          )}
        </>
      )}
    </section>
  );
}
