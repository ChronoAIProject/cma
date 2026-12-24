import { focusTarget } from '../../ui/focus';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import type { Cma, UsageMetricRow } from '@cma/client';
import { Button } from '../../ui/Button';
import styles from './MetricDetail.module.css';
import { useEscapeDismiss } from '../../ui/plate';
import { UsageIdentity } from './UsageIdentity';
import { Badge } from '../../ui/Badge';
import { UsageHistory } from '../UsageHistory';
import { UsageReceiptPanel } from './UsageReceiptPanel';
import { MetricChart } from './MetricChart';
import { AllocatedCapacity, AllocatedPeriod, MetricReading } from './MetricSummary';
import { MetricsNotice } from './MetricsNotice';
import { usageRowStatusPresentation } from './lifecyclePresentation';
import { useUsageSandboxDetail } from '../../data/usage/members';
import { metricLabels } from '../../data/usage/model';
import type { MetricsClient } from '../../api/usage';
import { invalidatesUsageReport, type MetricsFailure } from '../../data/usage/failure';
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
    focusTarget(sectionRef.current?.querySelector('[data-usage-detail-close]'), {
      preventScroll: true,
    });
  }, [active]);
  function closeHistory() {
    focusTarget(historyToggle.current);
    setShowHistory(false);
  }
  // Keep the mounted detail interactive while the same selection is revalidated.
  const detail = useUsageSandboxDetail(api, reportId, sandboxId, measured, active);
  useEffect(() => {
    if (detail.error && invalidatesUsageReport(detail.error)) onFailure(detail.error);
  }, [detail.error, onFailure]);
  const statusPresentation = detail.data
    ? usageRowStatusPresentation(detail.data.row, {
        reportStale: reportStale || detail.revalidating,
      })
    : undefined;
  return (
    <section
      ref={sectionRef}
      className={`usage-metric-detail ${styles.detail}`}
      aria-label="Sandbox usage details"
    >
      <div className="usage-section-heading">
        <h2>{detail.data?.row.name ?? sandboxId}</h2>
        <Button variant="outline" size="sm" data-usage-detail-close="true" onClick={onClose}>
          Close usage details
        </Button>
      </div>
      <MetricsNotice failure={detail.error} onRetry={detail.retry} />
      {detail.loading && (
        <AsyncStatus as="p" live="polite">
          Loading Sandbox usage details…
        </AsyncStatus>
      )}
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
            <div className="usage-metric-actions">
              <Button
                variant="outline"
                size="sm"
                onClick={() => onOwner?.(detail.data!.row.owner.subject)}
              >
                View this owner's usage
              </Button>
            </div>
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
          <AllocatedPeriod value={detail.data.row.allocated_period} overlay={admin} />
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
          <div className="usage-metric-actions">
            <Button
              ref={historyToggle}
              placement={styles.historyToggle}
              variant="outline"
              size="sm"
              aria-expanded={historyExpanded}
              onClick={() => setShowHistory((value) => !value)}
            >
              Lifecycle history
            </Button>
          </div>
          {historyExpanded && (
            <UsageHistory client={history} id={sandboxId} onClose={closeHistory} />
          )}
        </>
      )}
    </section>
  );
}
