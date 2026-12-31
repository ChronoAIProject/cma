import type { Ref } from 'react';
import type { UsageMetricReport } from '@cma/client';
import { Button } from '../../ui/Button';
import { IconRefreshOutline16 } from '../../ui/icons/IconRefreshOutline16';
import { displayQuantity, metricValue } from '../../data/usage/model';
import styles from './PersonalOverview.module.css';
import { sandboxCount } from './sandboxCount';

export function formatUsageDateTime(value: number | string) {
  const numeric = Number(value);
  const date = Number.isFinite(numeric) ? new Date(numeric * 1000) : new Date(value);
  return date.toLocaleString('en-SG', {
    timeZone: 'Asia/Singapore',
    day: 'numeric',
    month: 'short',
    hour: '2-digit',
    minute: '2-digit',
  });
}

export function UsageOverviewHeader({
  compact = false,
  personal = false,
  report,
  generatedAt,
  busy,
  refreshing,
  stale,
  onRefresh,
  refreshButtonRef,
}: {
  readonly compact?: boolean;
  readonly personal?: boolean;
  readonly report?: UsageMetricReport;
  readonly generatedAt?: number;
  readonly busy: boolean;
  readonly refreshing?: boolean;
  readonly stale?: boolean;
  readonly onRefresh: () => void;
  readonly refreshButtonRef?: Ref<HTMLButtonElement>;
}) {
  if (personal) {
    const summary = report?.summary;
    const current = summary?.total_allocated_capacity;
    const values = [
      ['Running', displayQuantity(summary?.running_count)],
      ['Total', displayQuantity(summary?.sandbox_count)],
      ['CPU', metricValue(current?.cpu_cores, 'cpu')],
      ['Memory', metricValue(current?.memory_bytes, 'memory')],
      ['Disk', metricValue(current?.disk_bytes, 'disk')],
    ] as const;
    return (
      <header className={styles.overview}>
        <div className={styles.heading}>
          <h2>Allocation overview</h2>
          <span className={styles.asOf}>
            {report && <>As of {formatUsageDateTime(generatedAt ?? report.as_of)} SGT</>}
            {busy || refreshing ? ' · Refreshing…' : stale ? ' · Refresh deferred' : ''}
          </span>
          <Button
            ref={refreshButtonRef}
            size="sm"
            variant="outline"
            aria-disabled={busy || undefined}
            icon={<IconRefreshOutline16 />}
            onClick={() => {
              if (!busy) onRefresh();
            }}
          >
            Refresh usage
          </Button>
        </div>
        <dl
          className={styles.totals}
          aria-label="Current allocation for this selection"
          aria-busy={busy}
        >
          {values.map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{summary ? value : '–'}</dd>
            </div>
          ))}
        </dl>
        {report && (
          <p className={styles.period}>
            Allocation period: {formatUsageDateTime(report.effective_range.from)} –{' '}
            {formatUsageDateTime(report.effective_range.to)} SGT.
          </p>
        )}
      </header>
    );
  }
  if (compact)
    return report?.summary ? (
      <header className="usage-report-heading">
        <p>
          {sandboxCount(report.summary.sandbox_count)} ·{' '}
          {formatUsageDateTime(report.effective_range.from)} –{' '}
          {formatUsageDateTime(report.effective_range.to)} SGT
          {(busy || refreshing) && ', refreshing…'}
          {!busy && !refreshing && stale && ', refresh deferred'}
        </p>
        <p className="usage-report-time">
          As of {formatUsageDateTime(generatedAt ?? report.as_of)} SGT
        </p>
      </header>
    ) : null;
  return (
    <header className="usage-overview">
      <div className="usage-report-heading">
        <h2>Allocation overview</h2>
        <div className="usage-overview-actions">
          {report && (
            <p className="usage-report-time">
              As of {formatUsageDateTime(generatedAt ?? report.as_of)} SGT
              {(busy || refreshing) && ', refreshing…'}
              {!busy && !refreshing && stale && ', refresh deferred'}
            </p>
          )}
          <Button
            ref={refreshButtonRef}
            variant="outline"
            size="sm"
            icon={<IconRefreshOutline16 />}
            disabled={busy}
            onClick={onRefresh}
          >
            Refresh usage
          </Button>
        </div>
      </div>
      {report?.summary && (
        <div className="usage-overview-meta">
          <p>
            {sandboxCount(report.summary.sandbox_count)} ·{' '}
            {displayQuantity(report.summary.running_count)} running
          </p>
          <p>
            Allocation period: {formatUsageDateTime(report.effective_range.from)} –{' '}
            {formatUsageDateTime(report.effective_range.to)} SGT.
          </p>
        </div>
      )}
    </header>
  );
}
