import { useCallback, useEffect, useId, useLayoutEffect, useRef } from 'react';
import {
  ApiError,
  type ActivityAction,
  type ActivityChannel,
  type ActivitySummary,
} from '@cma/client';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { Table, TableCell } from '../ui/Table';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import { ActivityCoverageNote } from './ActivityCoverageNote';
import { singaporeTime, type ActivityFilters } from './activityFilters';
import { ActivityResultCell } from './activityResult';
import type { OperatorClient } from './client';
import { operatorFailure } from './failure';
import { FailureNotice, RecordControls, Timestamp } from './records';
import { useOperatorRecords } from '../data/operatorRecords';

const COLUMNS = [
  { header: 'Recorded time (SGT)' },
  { header: 'Actor' },
  { header: 'Entry channel' },
  { header: 'Action' },
  { header: 'Target' },
  { header: 'Request result' },
  { header: 'Code' },
  { header: 'Request ID' },
];

export const CHANNELS: Record<ActivityChannel, string> = {
  web: 'Web',
  api: 'API · client unknown',
  cli: 'CLI · reported',
  sdk: 'SDK · reported',
  service: 'Service',
  unknown: 'Unknown',
};

function actionWord(action: ActivityAction): string {
  return action.charAt(0).toUpperCase() + action.slice(1);
}

export function actorLabel(row: ActivitySummary): string {
  if (row.actor === null) return 'No actor recorded';
  const name = row.actor_name?.trim();
  if (name) return name;
  return row.actor_reference ? `Unresolved actor · ${row.actor_reference}` : 'Unresolved actor';
}

function activityHasFilters(filters: ActivityFilters): boolean {
  return Boolean(
    filters.actor ||
    (filters.action && filters.action !== 'audit') ||
    filters.channel ||
    filters.result ||
    filters.from ||
    filters.before,
  );
}

function activityReadFailure(error: unknown) {
  const failure = operatorFailure(error);
  if (
    error instanceof ApiError &&
    (error.status === 401 || error.status === 403 || error.code === 'invalid_admin_request')
  ) {
    return failure;
  }
  return {
    ...failure,
    message: 'Could not load Activity records. Use Refresh records to try again.',
  };
}

function activityStatusMessage({
  count,
  pageNumber,
  offset,
  hasNext,
  filtered,
}: {
  readonly count: number;
  readonly pageNumber: number;
  readonly offset: number;
  readonly hasNext: boolean;
  readonly filtered: boolean;
}): string {
  const pageTail = hasNext ? 'More records available' : 'Last page';
  if (count === 0) {
    const emptyLead = filtered
      ? 'No activity records match these filters.'
      : 'No activity records to show in the retained history.';
    return `${emptyLead} Page ${String(pageNumber)} · 0 records · ${pageTail}.`;
  }
  const noun = count === 1 ? 'activity record' : 'activity records';
  return `Showing ${String(count)} ${noun}. Page ${String(pageNumber)} · Records ${String(offset + 1)}–${String(offset + count)} · ${pageTail}.`;
}

export function ActivityRecords({
  client,
  filters,
  onItemsLoaded,
  onAccessDenied,
  onStatusChange,
}: {
  readonly client: OperatorClient;
  readonly filters: ActivityFilters;
  readonly onItemsLoaded: (items: readonly ActivitySummary[]) => void;
  readonly onAccessDenied: () => void;
  readonly onStatusChange: (status: string) => void;
}) {
  const load = useCallback(
    (cursor: string | undefined, signal: AbortSignal) =>
      client.admin
        .listActivitySummary({
          cursor,
          signal,
          limit: 50,
          actor: filters.actor || undefined,
          action: filters.action === 'audit' ? undefined : filters.action || undefined,
          channel: filters.channel || undefined,
          result: filters.result || undefined,
          recordedFrom: singaporeTime(filters.from),
          recordedBefore: singaporeTime(filters.before),
          excludeSuccessfulReads: filters.action === 'audit' || undefined,
        })
        .catch((error: unknown) => {
          if (
            !signal.aborted &&
            error instanceof ApiError &&
            (error.status === 401 || error.status === 403)
          ) {
            onAccessDenied();
          }
          throw error;
        }),
    [client, filters, onAccessDenied],
  );
  const records = useOperatorRecords(client, ['activity', filters], load, activityReadFailure);
  const loadingReason = useId();
  const refreshAction = useAsyncAction({
    execute: records.refresh,
    availability: records.loading ? { allowed: false, reasonId: loadingReason } : { allowed: true },
    pendingLabel: 'Refreshing records…',
    unknownMessage: 'The Activity refresh did not complete.',
    reportUnexpectedError: () => console.warn('Unexpected Activity refresh failure.'),
  });
  const refresh = useRef<HTMLButtonElement>(null);
  const controlsRef = useRef<HTMLDivElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const { itemRef } = useFocusRecovery({
    rootRef,
    keys: records.page?.items.map((row) => row.id) ?? [],
    fallbackRef: refresh,
  });
  useLayoutEffect(() => {
    // The alert can land below the visible part of the panel while Refresh keeps focus.
    if (records.error && document.activeElement === refresh.current) {
      controlsRef.current?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
    }
  }, [records.error]);
  useEffect(() => {
    if (records.page !== undefined) onItemsLoaded(records.page.items);
  }, [records.page, onItemsLoaded]);
  const count = records.page?.items.length ?? 0;
  const statusAnnouncement =
    records.page !== undefined && !records.loading && records.error === undefined
      ? activityStatusMessage({
          count,
          pageNumber: records.pageNumber,
          offset: records.offset,
          hasNext: records.next !== undefined,
          filtered: activityHasFilters(filters),
        })
      : '';
  useEffect(() => {
    onStatusChange(statusAnnouncement);
  }, [onStatusChange, statusAnnouncement]);
  return (
    <div ref={rootRef} tabIndex={-1}>
      {records.page === undefined ? null : (
        <ActivityCoverageNote coverage={records.page.coverage} />
      )}
      <div ref={controlsRef}>
        <RecordControls
          {...records}
          refresh={refreshAction}
          refreshRef={refresh}
          position={
            records.page && !records.loading ? (
              <span>
                Page {records.pageNumber} ·{' '}
                {count === 0
                  ? '0 records'
                  : `Records ${records.offset + 1}–${records.offset + count}`}{' '}
                · {records.next ? 'More records available' : 'Last page'}
              </span>
            ) : undefined
          }
        />
        {records.loading && !refreshAction.busy && (
          <span id={loadingReason} hidden>
            Loading records
          </span>
        )}
        <FailureNotice failure={records.error} />
      </div>
      <div>
        <Table
          label="Activity"
          placement="operator-table"
          columns={COLUMNS}
          loading={records.loading}
          loadingLabel={records.page === undefined ? 'Loading records' : 'Refreshing records'}
          empty={
            records.page === undefined
              ? undefined
              : activityHasFilters(filters)
                ? 'No records match these filters.'
                : 'No records to show in the retained history.'
          }
        >
          {/* The API cursor orders each page by recorded time, then record ID. */}
          {records.page?.items.map((row) => (
            <tr key={row.id} ref={itemRef(row.id)}>
              <TableCell>
                {row.recorded_at === undefined ? (
                  <>
                    <div>Event time (SGT)</div>
                    <Timestamp value={row.at} />
                  </>
                ) : (
                  <>
                    <Timestamp value={row.recorded_at} />
                    {row.at !== row.recorded_at ? (
                      <details>
                        <summary>Event time (SGT)</summary>
                        <Timestamp value={row.at} />
                      </details>
                    ) : null}
                  </>
                )}
              </TableCell>
              <TableCell>{actorLabel(row)}</TableCell>
              <TableCell>{CHANNELS[row.channel ?? 'unknown']}</TableCell>
              <TableCell>
                {actionWord(row.action)}
                {row.method && row.route ? (
                  <div>
                    <code className="operator-id">
                      {row.method} {row.route}
                    </code>
                  </div>
                ) : null}
              </TableCell>
              <TableCell>
                {row.target === null ? null : row.target.kind === 'subject' ? (
                  <>User {row.target_name?.trim() || 'Name unavailable'}</>
                ) : (
                  <>
                    {row.target.kind} <code className="operator-id">{row.target.id}</code>
                  </>
                )}
              </TableCell>
              <TableCell>
                <ActivityResultCell row={row} />
              </TableCell>
              <TableCell mono>
                {'code' in row.outcome ? row.outcome.code : row.http_status}
              </TableCell>
              <TableCell mono>{row.request_id ?? 'Unknown'}</TableCell>
            </tr>
          ))}
        </Table>
      </div>
    </div>
  );
}
