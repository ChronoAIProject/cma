import { AsyncStatus } from '../../ui/AsyncStatus';
import {
  Fragment,
  useCallback,
  useContext,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
  type Ref,
} from 'react';
import type { Cma, UsageMetricReport, UsageMetricRow } from '@cma/client';
import { focusLostToDocument, focusTarget } from '../../ui/focus';
import { UsageReportProgress } from './UsageReportProgress';
import { useWarmUsageRanges } from '../../data/usage/warmRanges';
import { formatUsageDateTime, UsageOverviewHeader } from './UsageOverviewHeader';
import { Picker } from '../../ui/Picker';
import { MetricCharts } from './MetricCharts';
import { MetricDetail } from './MetricDetail';
import { MetricFilters } from './MetricFilters';
import { matchesAgentReport } from './agentReportScope';
import { OpsMetricFilters } from './OpsMetricFilters';
import { MetricSummary } from './MetricSummary';
import { UsageAllocationOverview } from './UsageAllocationOverview';
import { MetricTable } from './MetricTable';
import { MetricsNotice } from './MetricsNotice';
import { QueryIdentity } from '../../data/queryIdentity';
import { useAuthenticatedSubject } from '../../auth/identity';
import { resourceScopeId } from '../../data/sourceIdentity';
import { useUsageReport, useUsageVisible } from '../../data/usage/report';
import { clearReportOwner, reportKey } from '../../data/usage/reportCache';
import {
  UsageReportOwnerContext,
  anonymousReportOwner,
  type UsageReportOwner,
} from '../../data/usage/reportOwner';
import { invalidatesUsageReport, type MetricsFailure } from '../../data/usage/failure';
import type { Group, Metric, Selection } from '../../data/usage/model';
import type { MetricsClient } from '../../api/usage';
import { allocationSelection } from '../useUsageSelection';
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
  overview: Overview,
  ownerPanel,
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
  readonly actions?: (
    row: UsageMetricRow,
    disabled: boolean,
    identity?: string,
    close?: () => void,
  ) => ReactNode;
  readonly overview?: (props: {
    busy: boolean;
    onRefresh: () => void;
    refreshButtonRef: Ref<HTMLButtonElement>;
  }) => ReactNode;
  readonly ownerPanel?: (owner: string) => ReactNode;
  readonly agentPicker?: (
    draft: Selection,
    update: (value: Selection) => void,
    authorized: boolean,
    reportScope: string,
  ) => ReactNode;
}) {
  const effectiveSelection = useMemo(
    () => (measured ? selection : allocationSelection(selection)),
    [measured, selection],
  );
  const authority = useContext(QueryIdentity);
  const subject = useAuthenticatedSubject();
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
  const [view, setView] = useState<'sandboxes' | 'resources'>('sandboxes');
  const filtersRef = useRef<HTMLDivElement>(null);
  const selectOwner = (owner: string) => {
    onSelection({ ...effectiveSelection, owner, sandbox: '', search: '', agent: '' });
    filtersRef.current?.scrollIntoView?.({ block: 'start' });
    focusTarget(filtersRef.current, { preventScroll: true });
  };
  const [detail, setDetail] = useState<{
    api: MetricsClient;
    scope: string;
    sandbox: string;
  }>();
  const dashboardRef = useRef<HTMLElement>(null);
  const detailTriggerRef = useRef<HTMLElement | null>(null);
  const refreshButtonRef = useRef<HTMLButtonElement>(null);
  const retryButtonRef = useRef<HTMLButtonElement>(null);
  const signInLinkRef = useRef<HTMLAnchorElement>(null);
  const focusIntentRef = useRef<{
    readonly kind: 'refresh' | 'retry';
    readonly scope: string;
    readonly baselineSettled: number;
  } | null>(null);
  const [usageAction, setUsageAction] = useState<{
    readonly kind: 'refresh' | 'retry';
    readonly scope: string;
    readonly baselineSettled: number;
  } | null>(null);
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
    focusTarget(target);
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
      if (!authority.canRead()) return;
      if (failure.signInRequired) {
        clearReportOwner(api, principal.cacheKey, failure);
      } else if (reportId) {
        setBlocked({ report: reportId, failure });
      }
    },
    [api, authority, principal.cacheKey, reportId],
  );
  const failure = blocked?.report === reportId ? blocked?.failure : undefined;
  const detailScope = reportKey(effectiveSelection, admin, principal.cacheKey);
  const agentReportScope = JSON.stringify([
    subject,
    principal.principal,
    principal.cacheKey,
    authority.epoch,
    resourceScopeId(authority.sessionSignal),
    resourceScopeId(api),
    detailScope,
  ]);
  const report = !failure && !invalidatesUsageReport(state.error) ? displayedReport : undefined;
  const inventoryScope =
    !preview &&
    report &&
    report.scope.admin === admin &&
    (subject === undefined || report.scope.principal === subject) &&
    (principal.principal === undefined || report.scope.principal === principal.principal)
      ? {
          key: JSON.stringify([agentReportScope, report.scope.principal]),
          expiresAt: Number(report.expires_at) * 1000,
        }
      : undefined;
  if (
    detail &&
    (detail.api !== api || detail.scope !== detailScope || (authority.ready && !report))
  ) {
    setDetail(undefined);
  }
  const currentFailure = state.error ?? failure;
  const settledReport = !state.busy && !state.stale && !preview ? report : undefined;
  const sandboxReport =
    !currentFailure && settledReport?.scope.admin === false ? settledReport : undefined;
  const usageBusy = state.busy && !preview;
  const refreshReport = state.refresh;
  const settledCount = state.settledCount;
  const handleRefresh = useCallback(() => {
    const wasFocused = document.activeElement === refreshButtonRef.current;
    if (!refreshReport()) return;
    const action = {
      kind: 'refresh' as const,
      scope: detailScope,
      baselineSettled: settledCount,
    };
    if (wasFocused) focusIntentRef.current = action;
    setUsageAction(action);
  }, [detailScope, refreshReport, settledCount]);
  const handleRetry = useCallback(() => {
    const wasFocused = document.activeElement === retryButtonRef.current;
    if (failure !== undefined) setBlocked(undefined);
    if (!refreshReport()) return;
    const action = {
      kind: 'retry' as const,
      scope: detailScope,
      baselineSettled: settledCount,
    };
    if (wasFocused) focusIntentRef.current = action;
    setUsageAction(action);
  }, [detailScope, failure, refreshReport, settledCount]);
  useLayoutEffect(() => {
    const intent = focusIntentRef.current;
    if (intent === null) return;
    if (intent.scope !== detailScope) {
      focusIntentRef.current = null;
      return;
    }
    const lost = focusLostToDocument();
    const settled = settledCount !== intent.baselineSettled;
    if (settled) focusIntentRef.current = null;
    else if (intent.kind !== 'retry' || usageBusy) return;
    let target: HTMLElement | null = lost ? refreshButtonRef.current : null;
    if (settled && currentFailure?.signInRequired) {
      target = lost ? signInLinkRef.current : null;
    } else if (settled && currentFailure) {
      const retryButton = retryButtonRef.current;
      const refreshButton = refreshButtonRef.current;
      if (
        intent.kind === 'retry' &&
        retryButton &&
        !retryButton.disabled &&
        (lost || document.activeElement === refreshButton)
      )
        target = retryButton;
      else if (refreshButton?.disabled) return;
    }
    if (target) focusTarget(target, { preventScroll: true });
  }, [currentFailure, detailScope, settledCount, usageBusy]);
  if (state.error?.signInRequired)
    return (
      <div className="usage-metrics" data-usage-state="error">
        <MetricsNotice failure={state.error} onRetry={handleRetry} signInLinkRef={signInLinkRef} />
      </div>
    );
  const previewRange = report ? preview?.range : undefined;
  const progressBusy = state.busy || state.retrying;
  const showProgress = progressBusy || previewRange !== undefined;
  const activeAction = usageAction?.scope === detailScope ? usageAction : null;
  const actionSettled = activeAction !== null && settledCount > activeAction.baselineSettled;
  const usageAnnouncement =
    activeAction === null
      ? ''
      : !actionSettled
        ? activeAction.kind === 'retry'
          ? 'Retrying usage…'
          : 'Refreshing usage…'
        : currentFailure
          ? activeAction.kind === 'retry'
            ? 'Usage retry failed.'
            : 'Usage refresh failed.'
          : report
            ? `Usage updated (As of ${formatUsageDateTime(state.generatedAt ?? report.as_of)} SGT).`
            : '';
  const reportStale = state.stale || Boolean(preview) || Boolean(state.error);
  const safeActions = actions
    ? (row: UsageMetricRow, identity?: string, revalidating = false, close?: () => void) =>
        actions(row, state.busy || reportStale || revalidating, identity, close)
    : undefined;
  const resourceDetails = report && (
    <>
      <MetricSummary
        report={report}
        compact={!admin || !!Overview}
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
    <section
      ref={dashboardRef}
      className="usage-metrics"
      aria-label={admin ? 'Operations resource dashboard' : 'Your usage resources'}
      data-usage-requested-range={effectiveSelection.range}
      data-usage-state={
        preview ? 'preview' : state.error || failure ? 'error' : report ? 'committed' : 'pending'
      }
    >
      {admin && Overview && (
        <Overview busy={usageBusy} onRefresh={handleRefresh} refreshButtonRef={refreshButtonRef} />
      )}
      {!admin && (
        <UsageOverviewHeader
          personal
          report={report}
          generatedAt={state.generatedAt ?? preview?.generatedAt}
          busy={usageBusy}
          refreshing={!preview && state.refreshing}
          stale={!preview && state.stale}
          onRefresh={handleRefresh}
          refreshButtonRef={refreshButtonRef}
        />
      )}
      {admin ? (
        <div ref={filtersRef} tabIndex={-1}>
          <OpsMetricFilters
            api={api}
            selection={effectiveSelection}
            active={visible}
            onApply={onSelection}
          />
        </div>
      ) : (
        <MetricFilters
          api={api}
          selection={effectiveSelection}
          admin={admin}
          active={visible}
          onApply={onSelection}
          sandboxReport={sandboxReport}
          selectionUnavailable={Boolean(
            currentFailure ||
            (settledReport &&
              (settledReport.query.filters.sandbox_id !== effectiveSelection.sandbox ||
                (!settledReport.query.filters.search &&
                  Number(settledReport.summary?.sandbox_count) === 0))),
          )}
          agentPicker={
            agentPicker
              ? (draft, update) => {
                  const ownsSelection = (candidate: UsageMetricReport | undefined) =>
                    !admin &&
                    authority.ready &&
                    authority.canRead() &&
                    !authority.sessionSignal?.aborted &&
                    candidate?.scope.admin === false &&
                    (subject === undefined || candidate.scope.principal === subject) &&
                    (principal.principal === undefined ||
                      candidate.scope.principal === principal.principal) &&
                    matchesAgentReport(candidate, effectiveSelection) &&
                    candidate.query.filters.sandbox_id === draft.sandbox &&
                    Number(candidate.summary?.sandbox_count) > 0;
                  const authorized = ownsSelection(sandboxReport);
                  // state.report is the committed snapshot for the current report key.
                  // Preserve its picker during revalidation, while the settled gate controls new reads.
                  const rechecking =
                    !currentFailure && state.refreshing && ownsSelection(state.report);
                  return authorized || rechecking ? (
                    <Fragment key={agentReportScope}>
                      {agentPicker(draft, update, authorized, agentReportScope)}
                    </Fragment>
                  ) : (
                    <p>Choose a Sandbox to select an Agent.</p>
                  );
                }
              : undefined
          }
        />
      )}
      {admin &&
        authority.ready &&
        effectiveSelection.owner &&
        ownerPanel?.(effectiveSelection.owner)}
      {admin && (
        <UsageOverviewHeader
          compact={!!Overview}
          report={report}
          generatedAt={state.generatedAt ?? preview?.generatedAt}
          busy={usageBusy}
          refreshing={!preview && state.refreshing}
          stale={!preview && state.stale}
          onRefresh={handleRefresh}
          refreshButtonRef={refreshButtonRef}
        />
      )}
      <AsyncStatus
        className={showProgress ? undefined : 'sr-only'}
        live="polite"
        aria-atomic="true"
      >
        {showProgress ? (
          <UsageReportProgress
            range={effectiveSelection.range}
            previewRange={previewRange}
            busy={progressBusy}
            pending={Boolean(state.pending)}
            retrying={state.retrying}
            retryRequested={activeAction?.kind === 'retry' && !actionSettled}
            startedAt={state.startedAt}
            nextCheckAt={state.nextCheckAt}
            active={visible}
            live={false}
          />
        ) : (
          usageAnnouncement
        )}
      </AsyncStatus>
      <MetricsNotice
        failure={currentFailure}
        onRetry={handleRetry}
        retryButtonRef={retryButtonRef}
        signInLinkRef={signInLinkRef}
      />
      {selection.agent && (
        <p>
          Shared Sandbox usage: Agent selection resolves to its owned Sandbox. CPU, memory and disk
          are shared with its other Agents.
        </p>
      )}
      {report && (
        <section className="usage-report" aria-busy={(state.busy && !preview) || undefined}>
          {admin && !Overview && resourceDetails}
          <MetricTable
            key={detailScope}
            api={api}
            reportId={report.report_id}
            personalSandboxCount={
              !admin && inventoryScope && !reportStale ? report.summary?.sandbox_count : undefined
            }
            initialPage={initialPage}
            inventoryScope={inventoryScope}
            reportCoverage={admin && Overview ? undefined : report.summary?.allocated_period}
            sort={effectiveSelection.sort}
            order={effectiveSelection.order}
            admin={admin}
            active={visible}
            measured={measured}
            reportStale={reportStale}
            allocationMetric={allocationMetric}
            onAllocationMetricChange={setAllocationMetric}
            focusedMetric={admin || !measured ? undefined : metric}
            operations={
              !admin || Overview
                ? {
                    view,
                    setView,
                    selectOwner: admin ? selectOwner : undefined,
                    resourceDetails: (
                      <>
                        {resourceDetails}
                        {!admin && (
                          <UsageAllocationOverview
                            value={report.summary?.allocated_period ?? null}
                          />
                        )}
                      </>
                    ),
                  }
                : undefined
            }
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
          {detail && (
            <MetricDetail
              key={detail.sandbox}
              api={api}
              history={history}
              reportId={report.report_id}
              sandboxId={detail.sandbox}
              receiptAtMs={Number(report.effective_range.to) * 1000 - 1}
              measured={measured}
              reportStale={reportStale}
              active={visible}
              admin={admin}
              onClose={closeDetail}
              onOwner={selectOwner}
              onFailure={onFailure}
              actions={safeActions}
            />
          )}
        </section>
      )}
    </section>
  );
}
