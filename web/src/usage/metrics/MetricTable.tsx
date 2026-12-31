import { focusTarget } from '../../ui/focus';
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import type {
  UsageMetricPage,
  UsageMetricQuantity,
  UsageMetricRow,
  UsageMetricSort,
} from '@cma/client';
import { Button } from '../../ui/Button';
import { Picker } from '../../ui/Picker';
import { AllocationChart } from './AllocationChart';
import { UsageInventoryRow } from './UsageInventoryRow';
import { Table, type TableColumn } from '../../ui/Table';
import { Tab, TabList, TabPanel, Tabs } from '../../ui/Tabs';
import { OpsSandboxTable } from './OpsSandboxTable';
import styles from './OpsSandboxTable.module.css';
import { USAGE_SANDBOX_PAGE_SIZE, useUsageSandboxPage } from '../../data/usage/members';
import {
  useUsageSandboxPagination,
  type UsageInventoryScope,
} from '../../data/usage/sandboxPagination';
import type { Metric } from '../../data/usage/model';
import type { MetricsClient } from '../../api/usage';
import { sandboxCount } from './sandboxCount';
import { MetricsNotice } from './MetricsNotice';
import './UsageInventory.css';
import { invalidatesUsageReport, type MetricsFailure } from '../../data/usage/failure';
import type { AllocationCoverageEvidence } from './allocationCoverage';
import { sandboxRowDisambiguators, sandboxRowIdentity } from './sandboxRowIdentity';

export function MetricTable({
  api,
  reportId,
  personalSandboxCount,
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
  inventoryScope,
  onSort,
  onDetail,
  onFailure,
  actions,
  operations,
}: {
  readonly operations?: {
    view: 'sandboxes' | 'resources';
    setView: (view: 'sandboxes' | 'resources') => void;
    resourceDetails: ReactNode;
    selectOwner?: (owner: string) => void;
  };
  readonly api: MetricsClient;
  readonly reportId: string;
  readonly personalSandboxCount?: UsageMetricQuantity | null;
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
  readonly inventoryScope?: UsageInventoryScope;
  readonly focusedMetric?: Metric;
  readonly onSort: (sort: UsageMetricSort) => void;
  readonly onDetail: (row: UsageMetricRow, trigger?: HTMLElement | null) => void;
  readonly onFailure: (failure: MetricsFailure) => void;
  readonly actions?: (
    row: UsageMetricRow,
    identity?: string,
    disabled?: boolean,
    close?: () => void,
  ) => ReactNode;
}) {
  const inventoryRef = useRef<HTMLElement>(null);
  const sortPickerId = useId();
  const restoredSortPicker = useRef<HTMLElement | null>(null);
  const [headerClipped, setHeaderClipped] = useState(false);
  const inventoryView = operations?.view;
  useLayoutEffect(() => {
    const header = inventoryRef.current?.querySelector(
      inventoryView ? `.${styles.inventory} thead` : '.usage-inventory-table thead',
    );
    if (!header) return;
    const update = () => {
      const clipped =
        getComputedStyle(header).getPropertyValue('--usage-header-clipped').trim() === '1';
      const document = header.ownerDocument;
      // Move focus before removing the action to keep the user at the sort controls.
      if (clipped && header.contains(document.activeElement)) {
        const picker = document.getElementById(sortPickerId);
        restoredSortPicker.current = picker;
        focusTarget(picker, { preventScroll: true });
      }
      setHeaderClipped(clipped);
    };
    update();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(update);
    observer.observe(header);
    return () => observer.disconnect();
  }, [sortPickerId, inventoryView]);
  const [visibility, setVisibility] = useState({
    reportId,
    active,
    seenActive: active,
    reopened: false,
  });
  const reopened =
    visibility.reportId === reportId &&
    (visibility.reopened || (visibility.active !== active && active && visibility.seenActive));
  if (visibility.reportId !== reportId || visibility.active !== active) {
    setVisibility({
      reportId,
      active,
      seenActive: (visibility.reportId === reportId && visibility.seenActive) || active,
      reopened,
    });
  }
  const pagination = useUsageSandboxPagination(
    api,
    reportId,
    { sort, order },
    reopened ? undefined : initialPage,
    inventoryScope,
  );
  const query = useUsageSandboxPage(
    api,
    reportId,
    { sort, order, cursor: pagination.cursor },
    active && !pagination.useInitialPage,
  );
  const records = pagination.resolvePage(query);
  const page = records.displayPage;
  const loading = records.loading;
  const total = Number(personalSandboxCount ?? NaN);
  const firstPageRows =
    loading && !page && records.page === 1 && Number.isInteger(total) && total >= 0
      ? Math.min(total, USAGE_SANDBOX_PAGE_SIZE)
      : undefined;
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
  const rowStale = reportStale || records.revalidating || records.retaining;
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
  const chart = (
    <AllocationChart
      page={page}
      admin={admin}
      api={api}
      reportId={records.retaining && page ? page.report_id : reportId}
      reportCoverage={reportCoverage}
      active={active && !records.retaining}
      metric={allocationMetric}
      onMetricChange={onAllocationMetricChange}
      onFailure={onFailure}
    />
  );
  const sorting = (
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
  );
  return (
    <section ref={inventoryRef} className="usage-inventory" aria-label="Usage inventory">
      {operations ? (
        <Tabs selected={operations.view} onSelect={operations.setView}>
          <div className={styles.toolbar}>
            <TabList className={styles.views!} label="Usage views">
              <Tab id="sandboxes">Sandboxes</Tab>
              <Tab id="resources">Resource usage</Tab>
            </TabList>
            {sorting}
          </div>
          <MetricsNotice failure={records.error} onRetry={records.retry} />
          <TabPanel id="sandboxes" className={styles.panel}>
            <OpsSandboxTable
              items={page?.items}
              firstPageRows={firstPageRows}
              headerClipped={headerClipped}
              sort={sort}
              order={order}
              onSort={onSort}
              selectOwner={operations.selectOwner}
              loading={loading || records.revalidating}
              stale={rowStale}
              disabled={records.retaining || records.revalidating}
              onDetail={onDetail}
              actions={actions}
            />
          </TabPanel>
          <TabPanel id="resources" className={styles.panel}>
            {operations.resourceDetails}
            {chart}
          </TabPanel>
        </Tabs>
      ) : (
        <>
          {chart}
          <div className="usage-section-heading">
            <div>
              <h3>Sandboxes</h3>
              <p>Allocated resource-hours for the report period</p>
            </div>
            {sorting}
          </div>
          <MetricsNotice failure={records.error} onRetry={records.retry} />
          <Table
            label={measured ? 'Sandboxes and measured usage' : 'Sandboxes and allocated usage'}
            columns={columns}
            placement="usage-inventory-table"
            loading={loading || records.revalidating}
            loadingLabel={page ? 'Refreshing records' : 'Loading usage page'}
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
                  detailDisabled={records.retaining || records.revalidating}
                  onDetail={onDetail}
                  actions={actions}
                />
              );
            })}
          </Table>
        </>
      )}
      <div className="usage-metric-actions">
        <span>
          {page ? `${sandboxCount(page.total_count)} · ` : ''}
          {USAGE_SANDBOX_PAGE_SIZE} per page · page {records.page}
        </span>
        <Button
          size="sm"
          variant="outline"
          aria-disabled={!records.previous || undefined}
          tabIndex={records.previous ? undefined : -1}
          onClick={records.previous}
        >
          Previous usage page
        </Button>
        <Button
          size="sm"
          variant="outline"
          aria-disabled={!records.next || undefined}
          tabIndex={records.next ? undefined : -1}
          onClick={records.next}
        >
          Next usage page
        </Button>
      </div>
    </section>
  );
}
