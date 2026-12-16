import {
  ProtocolError,
  type UsageMetricReport,
  type UsageMetricSeries,
  type UsageMetricSort,
  type UsageReceiptQuery,
} from '@cma/client';
import type { UsageClient } from '../usage/client';
import type { Group, Metric, MetricsClient } from '../usage/metrics/model';
import { useUsageRead } from './usage';

const metrics = ['cpu', 'memory', 'disk'] as const;

export function useUsageAgentPage(
  api: UsageClient['agents'],
  sandbox: string,
  cursor: string | undefined,
  active: boolean,
  reportScope?: string,
) {
  return useUsageRead(
    ['agents', sandbox, cursor, reportScope],
    async (signal) => {
      const result = await api.list({ sandbox, cursor, limit: 50, signal });
      if (result.items.some((agent) => agent.sandboxId !== sandbox))
        throw new ProtocolError('Agent Sandbox selection did not match');
      return result;
    },
    active,
    api,
    'refresh',
  );
}

export function useUsageFilterOptions(
  api: MetricsClient,
  kind: Parameters<MetricsClient['options']>[0]['kind'],
  owner: string | undefined,
  input: { search: string; cursor?: string } | { selected: string },
  active: boolean,
) {
  return useUsageRead(
    ['filter-options', kind, owner, input],
    (signal) => api.options({ kind, owner, ...input, limit: 'selected' in input ? 1 : 50, signal }),
    active,
    api,
  );
}

export function useUsageCharts(
  api: MetricsClient,
  report: UsageMetricReport,
  group: Group,
  metric: Metric | undefined,
  active: boolean,
  initialCharts?: readonly UsageMetricSeries[],
) {
  return useUsageRead<readonly UsageMetricSeries[]>(
    ['chart', JSON.stringify([report.scope, report.query]), group, metric, report.report_id],
    (signal) =>
      Promise.all(
        (metric ? [metric] : metrics).map((value) =>
          api.series(report.report_id, { signal, metric: value, group_by: group, top: 10 }),
        ),
      ),
    active,
    api,
    'report-refresh',
    initialCharts,
  );
}

export const USAGE_SANDBOX_PAGE_SIZE = 50;

export function useUsageSandboxPage(
  api: MetricsClient,
  reportId: string,
  options: { cursor?: string; sort: UsageMetricSort; order: 'asc' | 'desc' },
  active: boolean,
) {
  return useUsageRead(
    ['sandbox-page', reportId, options],
    (signal) => api.sandboxes(reportId, { ...options, signal, limit: USAGE_SANDBOX_PAGE_SIZE }),
    active,
    api,
    'refresh',
  );
}

export function useUsageSandboxDetail(
  api: MetricsClient,
  reportId: string,
  sandboxId: string,
  measured: boolean,
  active: boolean,
) {
  return useUsageRead(
    ['sandbox-detail', sandboxId, measured, reportId],
    async (signal) => {
      const [row, ...series] = await Promise.all([
        api.sandbox(reportId, sandboxId, { signal }),
        ...(measured
          ? metrics.map((metric) =>
              api.series(reportId, { metric, group_by: 'sandbox', series_id: sandboxId, signal }),
            )
          : []),
      ]);
      return { row, series };
    },
    active,
    api,
    'report-refresh',
  );
}

export function useUsageReceipt(
  api: MetricsClient,
  sandbox: string,
  options: UsageReceiptQuery,
  active: boolean,
) {
  return useUsageRead(
    ['receipt', sandbox, options],
    async (signal) => ({ view: await api.receipt?.(sandbox, { ...options, signal }) }),
    active,
    api,
  );
}

export function useUsageResourceOptions(
  api: MetricsClient,
  reportId: string,
  kind: 'owner' | 'sandbox',
  search: string,
  cursor: string | undefined,
  active: boolean,
) {
  return useUsageRead(
    ['resource-options', reportId, kind, search, cursor],
    async (signal) => {
      if (kind === 'owner') {
        const page = await api.owners(reportId, { search, cursor, limit: 50, signal });
        return {
          next: page.next,
          options: page.items.map((owner) => ({
            value: owner.subject,
            label: owner.display_name
              ? owner.display_name + ' (' + owner.subject + ')'
              : owner.subject,
            name: owner.display_name || owner.subject,
          })),
        };
      }
      const page = await api.sandboxes(reportId, {
        cursor,
        limit: 50,
        sort: 'name',
        order: 'asc',
        signal,
      });
      return {
        next: page.next,
        options: page.items.map((sandbox) => {
          const name = sandbox.name.trim() || 'Unnamed Sandbox';
          return { value: sandbox.sandbox_id, label: name + ' (' + sandbox.sandbox_id + ')', name };
        }),
      };
    },
    active,
    api,
    'selection',
  );
}
