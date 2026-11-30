import { useCallback, useMemo, useRef, useState, type ReactNode } from 'react';
import type { Cma, UsageMetricRow } from '@cma/client';
import { UsageReportProgress } from './UsageReportProgress';
import { useWarmUsageRanges } from './warmRanges';
import { UsageOverviewHeader } from './UsageOverviewHeader';
import { Picker } from '../../ui/Picker';
import { MetricCharts } from './MetricCharts';
import { MetricDetail } from './MetricDetail';
import { MetricFilters } from './MetricFilters';
import { OpsMetricFilters } from './OpsMetricFilters';
import { MetricSummary } from './MetricSummary';
import { UsageAllocationOverview } from './UsageAllocationOverview';
import { MetricTable } from './MetricTable';
import { MetricsNotice } from './MetricsNotice';
import { useUsageReport, useUsageVisible } from './useReport';
import { clearReportOwner, reportKey } from './reportCache';
import {
  UsageReportOwnerContext,
  anonymousReportOwner,
  type UsageReportOwner,
} from './reportOwner';
import type { MetricsFailure } from './failure';
import type { Group, Metric, MetricsClient, Selection } from './model';
import { allocationSelection } from './selection';
import { SelectedResourceLabels } from './selectedResourceLabel';
import './Metrics.css';

export function MetricsDashboard(props: Parameters<typeof MetricsDashboardContent>[0]) {
  return (
    <UsageReportOwnerContext value={props.principal ?? anonymousReportOwner}>
      <SelectedResourceLabels
        key={JSON.stringify([props.principal?.cacheKey, props.principal?.principal, props.admin])}
        scope={props.api}
      >
        <MetricsDashboardContent {...props} />
      </SelectedResourceLabels>
    </UsageReportOwnerContext>
  );
}

function MetricsDashboardContent({
  api,
  history,
  admin,
  principal = anonymousReportOwner,
  forceOnMount = false,
  selection,
  onSelection,
  active = true,
  measured = false,
  actions,
  agentPicker,
}: {
  readonly api: MetricsClient;
  readonly history: Pick<Cma['usage'], 'events'>;
  readonly admin: boolean;
  readonly principal?: UsageReportOwner;
  readonly forceOnMount?: boolean;
  readonly selection: Selection;
  readonly onSelection: (value: Selection) => void;
  readonly active?: boolean;
  readonly measured?: boolean;
  readonly actions?: (row: UsageMetricRow, disabled: boolean, identity?: string) => ReactNode;
  readonly agentPicker?: (draft: Selection, update: (value: Selection) => void) => ReactNode;
}) {
  const effectiveSelection = useMemo(
    () => (measured ? selection : allocationSelection(selection)),
    [measured, selection],
  );
  const visible = useUsageVisible(active);
  const state = useUsageReport(
    api,
    effectiveSelection,
    admin,
    active,
    principal,
    forceOnMount,
    measured,
    true,
  );
  const needsDailyPreview =
    !state.report &&
    Boolean(state.pending) &&
    (effectiveSelection.range === '7d' || effectiveSelection.range === '30d');
  useWarmUsageRanges(
    api,
    effectiveSelection,
    admin,
    principal,
    visible && !state.error && (needsDailyPreview || Boolean(state.report && !state.refreshing)),
    needsDailyPreview,
  );
  const [group, setGroup] = useState<Group>('total');
  const [metric, setMetric] = useState<Metric>('cpu');
  const [allocationMetric, setAllocationMetric] = useState<Metric>('cpu');
  const [detail, setDetail] = useState<{
    api: MetricsClient;
    scope: string;
    sandbox: string;
  }>();
  const dashboardRef = useRef<HTMLDivElement>(null);
  const detailTriggerRef = useRef<HTMLElement | null>(null);
  const [blocked, setBlocked] = useState<{ report: string; failure: MetricsFailure }>();
  const closeDetail = useCallback(() => {
    const sandboxId = detail?.sandbox;
    const trigger = detailTriggerRef.current;
    detailTriggerRef.current = null;
    setDetail(undefined);
    const target = trigger?.isConnected
      ? trigger
      : sandboxId === undefined
        ? null
        : (Array.from(
            dashboardRef.current?.querySelectorAll<HTMLElement>('[data-usage-sandbox-trigger]') ??
              [],
          ).find((element) => element.dataset.usageSandboxTrigger === sandboxId) ?? null);
    target?.focus({ preventScroll: true });
  }, [detail?.sandbox]);
  const preview = state.report ? undefined : state.fallback;
  const displayedReport = state.report ?? preview?.report;
  const reportId = displayedReport?.report_id;
  const initial = preview ? preview.initial : state.initial;
  const projection = preview ? preview.initialProjection : state.initialProjection;
  const initialPage =
    projection?.first_page?.sort === effectiveSelection.sort &&
    projection?.first_page?.order === effectiveSelection.order
      ? initial?.rows
      : undefined;
  const initialCharts = initial?.charts;
  const onFailure = useCallback(
    (failure: MetricsFailure) => {
      if (failure.signInRequired) {
        clearReportOwner(api, principal.cacheKey, failure);
      } else if (reportId) {
        setBlocked({ report: reportId, failure });
      }
    },
    [api, principal.cacheKey, reportId],
  );
  const failure = blocked?.report === reportId ? blocked?.failure : undefined;
  // A replacement snapshot in the same selection can update an open detail in place.
  const detailScope = reportKey(effectiveSelection, admin, principal.cacheKey);
  const report = !failure ? displayedReport : undefined;
  if (detail && (detail.api !== api || detail.scope !== detailScope || !report)) {
    setDetail(undefined);
  }
  if (state.error?.signInRequired)
    return (
      <div className="usage-metrics" data-usage-state="error">
        <MetricsNotice failure={state.error} onRetry={state.refresh} />
      </div>
    );
  const reportStale = state.stale || Boolean(preview) || Boolean(state.error);
  const safeActions = actions
    ? (row: UsageMetricRow, identity?: string, revalidating = false) =>
        actions(row, state.busy || reportStale || revalidating, identity)
    : undefined;
  const resourceDetails = report && (
    <>
      <MetricSummary
        report={report}
        measured={measured}
        selectedMetric={admin ? undefined : metric}
        onMetric={admin ? undefined : setMetric}
      />
      {admin && measured && (
        <Picker
          label="Chart grouping"
          value={group}
          options={[
            { value: 'total', label: 'Total' },
            { value: 'owner', label: 'By owner' },
            { value: 'sandbox', label: 'By Sandbox' },
          ]}
          onChange={setGroup}
        />
      )}
      {measured && (
        <MetricCharts
          api={api}
          report={report}
          group={admin ? group : 'total'}
          metric={admin ? undefined : metric}
          active={visible}
          initialCharts={initialCharts}
          onFailure={onFailure}
        />
      )}
    </>
  );
  return (
    <div
      ref={dashboardRef}
      className="usage-metrics"
      aria-label={admin ? 'Operations resource dashboard' : 'Your usage resources'}
      data-usage-requested-range={effectiveSelection.range}
      data-usage-state={
        preview ? 'preview' : state.error || failure ? 'error' : report ? 'committed' : 'pending'
      }
    >
      {admin ? (
        <OpsMetricFilters
          api={api}
          selection={effectiveSelection}
          active={visible}
          onApply={onSelection}
        />
      ) : (
        <MetricFilters
          api={api}
          selection={effectiveSelection}
          admin={admin}
          active={visible}
          onApply={onSelection}
          sandboxReport={
            !state.busy &&
            !state.stale &&
            !preview &&
            !state.error &&
            !failure &&
            report?.scope.admin === false
              ? report
              : undefined
          }
          selectionUnavailable={Boolean(
            state.error ||
            failure ||
            (!state.busy &&
              !state.stale &&
              !preview &&
              report &&
              (report.query.filters.sandbox_id !== effectiveSelection.sandbox ||
                Number(report.summary?.sandbox_count) === 0)),
          )}
          agentPicker={
            agentPicker
              ? (draft, update) => {
                  const ownsSelection =
                    !admin &&
                    !state.busy &&
                    !state.stale &&
                    !preview &&
                    !state.error &&
                    report?.scope.admin === false &&
                    report.query.filters.sandbox_id === draft.sandbox &&
                    Number(report.summary?.sandbox_count) > 0;
                  return ownsSelection ? (
                    agentPicker(draft, update)
                  ) : (
                    <p>Choose a Sandbox and apply filters to select an Agent.</p>
                  );
                }
              : undefined
          }
        />
      )}
      <UsageOverviewHeader
        report={report}
        generatedAt={state.generatedAt ?? preview?.generatedAt}
        busy={state.busy && !preview}
        refreshing={!preview && state.refreshing}
        stale={!preview && state.stale}
        onRefresh={state.refresh}
      />
      <UsageReportProgress
        range={effectiveSelection.range}
        previewRange={report ? preview?.range : undefined}
        busy={state.busy || state.retrying}
        pending={Boolean(state.pending)}
        retrying={state.retrying}
        startedAt={state.startedAt}
        nextCheckAt={state.nextCheckAt}
        active={visible}
      />
      <MetricsNotice failure={state.error ?? failure} onRetry={state.refresh} />
      {selection.agent && (
        <p>
          Shared Sandbox usage: Agent selection resolves to its owned Sandbox. CPU, memory and disk
          are shared with its other Agents.
        </p>
      )}
      {report && (
        <section className="usage-report" aria-busy={(state.busy && !preview) || undefined}>
          {!admin && <UsageAllocationOverview value={report.summary?.allocated_period ?? null} />}
          {admin && resourceDetails}
          <MetricTable
            key={report.report_id}
            api={api}
            reportId={report.report_id}
            initialPage={initialPage}
            reportCoverage={report.summary?.allocated_period}
            sort={effectiveSelection.sort}
            order={effectiveSelection.order}
            admin={admin}
            active={visible}
            measured={measured}
            reportStale={reportStale}
            allocationMetric={allocationMetric}
            onAllocationMetricChange={setAllocationMetric}
            focusedMetric={admin || !measured ? undefined : metric}
            onSort={(sort) =>
              onSelection({
                ...effectiveSelection,
                sort,
                order:
                  effectiveSelection.sort === sort && effectiveSelection.order === 'asc'
                    ? 'desc'
                    : 'asc',
              })
            }
            onDetail={(row, trigger) => {
              detailTriggerRef.current = trigger ?? null;
              setDetail({ api, scope: detailScope, sandbox: row.sandbox_id });
            }}
            onFailure={onFailure}
            actions={safeActions}
          />
          {!admin && resourceDetails}
          {detail && (
            <MetricDetail
              key={detail.sandbox}
              api={api}
              history={history}
              reportId={report.report_id}
              sandboxId={detail.sandbox}
              measured={measured}
              reportStale={reportStale}
              active={visible}
              admin={admin}
              onClose={closeDetail}
              onOwner={(owner) => onSelection({ ...selection, owner, sandbox: '', agent: '' })}
              onFailure={onFailure}
              actions={safeActions}
            />
          )}
        </section>
      )}
    </div>
  );
}
