import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import type { UsageMetricPage, UsageMetricRow, UsageMetricSort } from '@cma/client';
import { Button } from '../../ui/Button';
import { Picker } from '../../ui/Picker';
import { AllocationChart } from './AllocationChart';
import { UsageInventoryRow } from './UsageInventoryRow';
import { Table, type TableColumn } from '../../ui/Table';
import { useUsageRead } from './useReport';
import type { Metric, MetricsClient } from './model';
import { sandboxCount } from './sandboxCount';
import { MetricsNotice } from './MetricsNotice';
import './UsageInventory.css';
import { invalidatesUsageReport, type MetricsFailure } from './failure';
import type { AllocationCoverageEvidence } from './allocationCoverage';
import { sandboxRowDisambiguators, sandboxRowIdentity } from './sandboxRowIdentity';

export function MetricTable({
  api,
  reportId,
  reportCoverage,
  sort,
  order,
  admin,
  active,
  measured,
  reportStale = false,
  allocationMetric,
  onAllocationMetricChange,
  initialPage,
  onSort,
  onDetail,
  onFailure,
  actions,
}: {
  readonly api: MetricsClient;
  readonly reportId: string;
  readonly reportCoverage?: AllocationCoverageEvidence;
  readonly sort: UsageMetricSort;
  readonly order: 'asc' | 'desc';
  readonly admin: boolean;
  readonly active: boolean;
  readonly measured: boolean;
  readonly reportStale?: boolean;
  readonly allocationMetric: Metric;
  readonly onAllocationMetricChange: (metric: Metric) => void;
  readonly initialPage?: UsageMetricPage;
  readonly focusedMetric?: Metric;
  readonly onSort: (sort: UsageMetricSort) => void;
  readonly onDetail: (row: UsageMetricRow, trigger?: HTMLElement | null) => void;
  readonly onFailure: (failure: MetricsFailure) => void;
  readonly actions?: (row: UsageMetricRow, identity?: string) => ReactNode;
}) {
  const inventoryRef = useRef<HTMLElement>(null);
  const sortPickerId = useId();
  const restoredSortPicker = useRef<HTMLElement | null>(null);
  const [headerClipped, setHeaderClipped] = useState(false);
  useLayoutEffect(() => {
    const header = inventoryRef.current?.querySelector('.usage-inventory-table thead');
    if (!header) return;
    const update = () => {
      const clipped =
        getComputedStyle(header).getPropertyValue('--usage-header-clipped').trim() === '1';
      const document = header.ownerDocument;
      // Move focus before removing the action to keep the user at the sort controls.
      if (clipped && header.contains(document.activeElement)) {
        const picker = document.getElementById(sortPickerId);
        restoredSortPicker.current = picker;
        picker?.focus({ preventScroll: true });
      }
      setHeaderClipped(clipped);
    };
    update();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(update);
    observer.observe(header);
    return () => observer.disconnect();
  }, [sortPickerId]);
  const pageKey = `${sort}:${order}`;
  const [paging, setPaging] = useState<{ key: string; cursors: readonly (string | undefined)[] }>({
    key: pageKey,
    cursors: [undefined],
  });
  if (paging.key !== pageKey) setPaging({ key: pageKey, cursors: [undefined] });
  const cursors = paging.key === pageKey ? paging.cursors : [undefined];
  const setCursors = (
    update: (previous: readonly (string | undefined)[]) => readonly (string | undefined)[],
  ) => setPaging({ key: pageKey, cursors: update(cursors) });
  const cursor = cursors[cursors.length - 1];
  const [visibility, setVisibility] = useState({ active, seenActive: active, reopened: false });
  const reopened =
    visibility.active === active
      ? visibility.reopened
      : visibility.reopened || (active && visibility.seenActive);
  if (visibility.active !== active) {
    setVisibility({ active, seenActive: visibility.seenActive || active, reopened });
  }
  const load = useCallback(
    (signal: AbortSignal) => api.sandboxes(reportId, { signal, limit: 50, cursor, sort, order }),
    [api, reportId, cursor, sort, order],
  );
  const useInitialPage = cursor === undefined && initialPage !== undefined && !reopened;
  const records = useUsageRead(load, active && !useInitialPage, api);
  const page = useInitialPage ? initialPage : records.data;
  const loading = records.loading && !page;
  useLayoutEffect(() => {
    const picker = restoredSortPicker.current;
    if (!picker) return;
    if (!headerClipped || picker.ownerDocument.activeElement !== picker) {
      restoredSortPicker.current = null;
      return;
    }
    // A pending sort can add the chart back above the picker as its rows arrive.
    picker.scrollIntoView?.({ block: 'nearest' });
    if (!loading) restoredSortPicker.current = null;
  }, [headerClipped, loading]);
  const disambiguators = page ? sandboxRowDisambiguators(page.items) : undefined;
  const rowStale = reportStale || records.revalidating;
  useEffect(() => {
    if (records.error && invalidatesUsageReport(records.error)) onFailure(records.error);
  }, [records.error, onFailure]);
  const column = (header: string, key?: UsageMetricSort): TableColumn => ({
    header,
    ...(key
      ? {
          sort:
            sort === key
              ? order === 'asc'
                ? ('ascending' as const)
                : ('descending' as const)
              : undefined,
          onSort: headerClipped ? undefined : () => onSort(key),
        }
      : {}),
  });
  const columns = [
    column('Sandbox', 'name'),
    column('CPU (core-hours)', 'allocated_cpu_core_hours'),
    column('Memory (GiB-hours)', 'allocated_memory_gib_hours'),
    column('Disk (GiB-hours)', 'allocated_disk_gib_hours'),
  ];
  const sortOptions: { value: UsageMetricSort; label: string }[] = [
    { value: 'name', label: 'Sandbox name' },
    ...(admin ? [{ value: 'owner' as const, label: 'Owner' }] : []),
    { value: 'status', label: 'Status' },
    { value: 'last_activity_at', label: 'Last activity' },
    { value: 'allocated_cpu_core_hours', label: 'Allocated CPU' },
    { value: 'allocated_memory_gib_hours', label: 'Allocated memory' },
    { value: 'allocated_disk_gib_hours', label: 'Allocated disk' },
    ...(measured
      ? [
          { value: 'cpu_mean_cores' as const, label: 'Measured CPU' },
          { value: 'memory_mean_bytes' as const, label: 'Measured memory' },
          { value: 'disk_latest_bytes' as const, label: 'Measured disk' },
        ]
      : []),
  ];
  return (
    <section ref={inventoryRef} className="usage-inventory" aria-label="Usage inventory">
      <AllocationChart
        page={page}
        admin={admin}
        api={api}
        reportId={reportId}
        reportCoverage={reportCoverage}
        active={active}
        metric={allocationMetric}
        onMetricChange={onAllocationMetricChange}
        onFailure={onFailure}
      />
      <div className="usage-section-heading">
        <div>
          <h3>Sandboxes</h3>
          <p>Allocated resource-hours for the report period</p>
        </div>
        <div className="usage-metric-actions">
          <Picker
            id={sortPickerId}
            label="Sort usage inventory"
            value={sort}
            options={sortOptions}
            onChange={onSort}
          />
          <Button
            size="sm"
            variant="outline"
            aria-label={`Sort ${order === 'asc' ? 'descending' : 'ascending'}`}
            onClick={() => onSort(sort)}
          >
            {order === 'asc' ? 'Ascending ↑' : 'Descending ↓'}
          </Button>
        </div>
      </div>
      <MetricsNotice failure={records.error} onRetry={records.retry} />
      <Table
        label={measured ? 'Sandboxes and measured usage' : 'Sandboxes and allocated usage'}
        columns={columns}
        placement="usage-inventory-table"
        loading={loading}
        loadingLabel="Loading usage page"
        empty={page ? 'No Sandboxes match this selection.' : undefined}
      >
        {page?.items.map((row) => {
          const disambiguator = disambiguators?.get(row.sandbox_id);
          return (
            <UsageInventoryRow
              key={row.sandbox_id}
              row={row}
              identity={sandboxRowIdentity(row, disambiguator)}
              disambiguated={disambiguator !== undefined}
              admin={admin}
              measured={measured}
              reportStale={rowStale}
              onDetail={onDetail}
              actions={actions}
            />
          );
        })}
      </Table>
      <div className="usage-metric-actions">
        <span>
          {page ? `${sandboxCount(page.total_count)} · ` : ''}50 per page · page {cursors.length}
        </span>
        <Button
          size="sm"
          variant="outline"
          disabled={records.loading || cursors.length === 1}
          onClick={() => setCursors((previous) => previous.slice(0, -1))}
        >
          Previous usage page
        </Button>
        <Button
          size="sm"
          variant="outline"
          disabled={records.loading || !page?.next}
          onClick={() => {
            const next = page?.next;
            if (next && !cursors.includes(next)) setCursors((previous) => [...previous, next]);
          }}
        >
          Next usage page
        </Button>
      </div>
    </section>
  );
}
