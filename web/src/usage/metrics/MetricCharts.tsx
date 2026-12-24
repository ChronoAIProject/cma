import { AsyncStatus } from '../../ui/AsyncStatus';
import { useEffect } from 'react';
import type { UsageMetricReport, UsageMetricSeries } from '@cma/client';
import { MetricChart } from './MetricChart';
import { MetricsNotice } from './MetricsNotice';
import { useUsageCharts } from '../../data/usage/members';
import type { Group, Metric } from '../../data/usage/model';
import type { MetricsClient } from '../../api/usage';
import { invalidatesUsageReport, type MetricsFailure } from '../../data/usage/failure';

export function MetricCharts({
  api,
  report,
  group,
  metric,
  active,
  initialCharts,
  onFailure,
}: {
  readonly api: MetricsClient;
  readonly report: UsageMetricReport;
  readonly group: Group;
  readonly metric?: Metric;
  readonly active: boolean;
  readonly initialCharts?: readonly UsageMetricSeries[];
  readonly onFailure: (failure: MetricsFailure) => void;
}) {
  const requestedMetrics: readonly Metric[] = metric ? [metric] : ['cpu', 'memory', 'disk'];
  const initial =
    group === 'total' &&
    initialCharts &&
    requestedMetrics.every((requested) =>
      initialCharts.some((series) => series.metric === requested),
    )
      ? initialCharts.filter((series) => requestedMetrics.includes(series.metric))
      : undefined;
  const charts = useUsageCharts(
    api,
    report,
    group,
    metric,
    active && initial === undefined,
    initial,
  );
  useEffect(() => {
    if (charts.error && invalidatesUsageReport(charts.error)) onFailure(charts.error);
  }, [charts.error, onFailure]);
  return (
    <section aria-label="Measured resource charts">
      <MetricsNotice failure={charts.error} onRetry={charts.retry} />
      {charts.loading && (
        <AsyncStatus as="p" live="polite">
          Loading measured charts…
        </AsyncStatus>
      )}
      {group === 'owner' && <p>Top owners and Other cover the entire selected cohort.</p>}
      {requestedMetrics.map((metric) => (
        <MetricChart
          key={JSON.stringify([report.scope, report.query, group, metric])}
          series={(initial ?? charts.data)?.find((series) => series.metric === metric)}
          capacity={
            group === 'total'
              ? report.summary?.total_allocated_capacity[
                  metric === 'cpu'
                    ? 'cpu_cores'
                    : metric === 'memory'
                      ? 'memory_bytes'
                      : 'disk_bytes'
                ]
              : undefined
          }
        />
      ))}
    </section>
  );
}
