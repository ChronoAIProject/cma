import type { UsageMetricReport } from '@cma/client';
import type { Selection } from '../../data/usage/model';

/** Agent discovery uses the filters of the committed personal report. */
export function matchesAgentReport(report: UsageMetricReport, selection: Selection) {
  const { query } = report;
  const filters = query.filters;
  return (
    report.status === 'ready' &&
    filters.owner == null &&
    (filters.runtime_version ?? '') === selection.runtime &&
    (filters.sandbox_id ?? '') === selection.sandbox &&
    (filters.agent_id ?? '') === selection.agent &&
    filters.search.trim().toLowerCase() === selection.search.trim().toLowerCase() &&
    filters.statuses.join(',') === selection.status &&
    (selection.range !== 'custom' ||
      (Number(query.from) === Math.floor(Date.parse(selection.from) / 1000) &&
        Number(query.to) === Math.floor(Date.parse(selection.to) / 1000)))
  );
}
