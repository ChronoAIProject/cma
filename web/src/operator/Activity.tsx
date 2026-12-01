import { Picker } from '../ui/Picker';
import { useCallback, useEffect, useId, useRef, useState } from 'react';
import {
  ApiError,
  type ActivityAction,
  type ActivityChannel,
  type ActivityResult,
  type ActivitySummary,
} from '@cma/client';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { Table, TableCell } from '../ui/Table';
import { IconSearchOutline16 } from '../ui/icons';
import { ActivityResultCell, OUTCOMES } from './activityResult';
import type { OperatorClient } from './client';
import { FailureNotice, RecordControls, Timestamp, stateWord, useRecords } from './records';

const ENTRY_CHANNEL_LABEL = 'Entry channel';
const REQUEST_RESULT_LABEL = 'Request result';

const COLUMNS = [
  { header: 'Recorded time (SGT)' },
  { header: 'Actor' },
  { header: ENTRY_CHANNEL_LABEL },
  { header: 'Action' },
  { header: 'Target' },
  { header: REQUEST_RESULT_LABEL },
  { header: 'Code' },
  { header: 'Request ID' },
];

const CHANNELS: Record<ActivityChannel, string> = {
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

function actorLabel(row: ActivitySummary): string {
  if (row.actor === null) return 'No actor recorded';
  const name = row.actor_name?.trim();
  if (name) return name;
  return row.actor_reference ? `Unresolved actor · ${row.actor_reference}` : 'Unresolved actor';
}

const actions: readonly ActivityAction[] = [
  'authenticate',
  'create',
  'read',
  'list',
  'update',
  'delete',
  'configure',
  'gateway_record_write',
  'gateway_record_read',
  'gateway_record_delete',
];

type ActorOption = { readonly value: string; readonly label: string };

type ActivityFilters = {
  actor: string;
  action: ActivityAction | 'audit' | '';
  channel: ActivityChannel | '';
  result: ActivityResult | '';
  from: string;
  before: string;
};

const INVALID_DATE_RANGE_MESSAGE = 'Recorded from must be earlier than Recorded before.';

const singaporeTime = (value: string) => {
  if (!value) return undefined;
  if (/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(value)) return `${value}:00+08:00`;
  if (/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}$/.test(value)) return `${value}+08:00`;
  return undefined;
};

function activityDateRangeError(from: string, before: string): string | undefined {
  if (!from || !before) return undefined;
  const start = singaporeTime(from);
  const end = singaporeTime(before);
  const startMs = start ? Date.parse(start) : Number.NaN;
  const endMs = end ? Date.parse(end) : Number.NaN;
  if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || startMs >= endMs) {
    return INVALID_DATE_RANGE_MESSAGE;
  }
  return undefined;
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

export function Activity({
  client,
  canSearchActors = false,
}: {
  readonly client: OperatorClient;
  readonly canSearchActors?: boolean;
}) {
  const [actor, setActor] = useState('');
  const [action, setAction] = useState<ActivityAction | 'audit' | ''>('audit');
  const [channel, setChannel] = useState<ActivityChannel | ''>('');
  const [outcome, setOutcome] = useState<ActivityResult | ''>('');
  const [from, setFrom] = useState('');
  const [before, setBefore] = useState('');
  const [filters, setFilters] = useState<ActivityFilters>({
    actor,
    action,
    channel,
    result: outcome,
    from,
    before,
  });
  const [resultStatus, setResultStatus] = useState('');
  const [search, setSearch] = useState('');
  const [reply, setReply] = useState<{ text: string; options?: readonly ActorOption[] }>();
  const [selection, setSelection] = useState<ActorOption>();
  const [recent, setRecent] = useState<readonly ActorOption[]>([]);
  const clearActorData = useCallback(() => {
    setActor('');
    setSearch('');
    setReply(undefined);
    setSelection(undefined);
    setRecent([]);
  }, []);
  const rangeErrorId = useId();
  const fromInput = useRef<HTMLInputElement>(null);
  const rangeError = activityDateRangeError(from, before);
  const rangeInvalid = rangeError !== undefined;
  const rangeDescribedBy = rangeInvalid ? rangeErrorId : undefined;
  const filterKey = JSON.stringify(filters);
  const text = search.trim();
  const bytes = new TextEncoder().encode(text).length;
  const searching = canSearchActors && bytes >= 2 && bytes <= 128;
  const result = searching && reply?.text === text ? reply : undefined;
  useEffect(() => {
    if (!searching) return;
    const controller = new AbortController();
    const timer = setTimeout(() => {
      void client.admin.searchActivityActors(text, { signal: controller.signal }).then(
        (people) => {
          if (controller.signal.aborted) return;
          setReply({
            text,
            options: people.map((person) => ({
              value: person.subject,
              label: person.display_name?.trim() || 'Name unavailable',
            })),
          });
        },
        () => {
          if (!controller.signal.aborted) setReply({ text });
        },
      );
    }, 250);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [client, searching, text]);
  const rememberActors = useCallback((items: readonly ActivitySummary[]) => {
    setRecent((previous) => {
      const known = new Map(previous.map((option) => [option.value, option]));
      for (const row of items) {
        if (row.actor === null || known.has(row.actor)) continue;
        known.set(row.actor, {
          value: row.actor,
          label: actorLabel(row),
        });
      }
      return [...known.values()].sort((a, b) => a.label.localeCompare(b.label));
    });
  }, []);
  const choices = new Map<string, ActorOption>([['', { value: '', label: 'All actors' }]]);
  for (const option of text ? (result?.options ?? []) : recent) choices.set(option.value, option);
  if (text && bytes <= 255 && !choices.has(text))
    choices.set(text, { value: text, label: `Use exact actor ID ${text}` });
  if (selection && !choices.has(selection.value)) choices.set(selection.value, selection);
  return (
    <section aria-label="Operator activity">
      <h2>Activity</h2>
      <p>Newest recorded first.</p>
      <p>
        Actor identifies who made the request. The target may belong to a different owner. The entry
        channel shows how the request reached CMA.
      </p>
      <form
        className="operator-filters"
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          if (rangeError !== undefined) {
            fromInput.current?.focus();
            return;
          }
          const nextFilters: ActivityFilters = {
            actor,
            action,
            channel,
            result: outcome,
            from,
            before,
          };
          if (JSON.stringify(nextFilters) !== filterKey) setResultStatus('');
          setFilters(nextFilters);
        }}
      >
        <label className="operator-field">
          <span>{canSearchActors ? 'Find actor by name or ID' : 'Find actor by ID'}</span>
          <Input
            type="search"
            value={search}
            maxLength={255}
            onChange={(event) => {
              const next = event.target.value;
              if (next.trim() !== text) setReply(undefined);
              setSearch(next);
            }}
          />
          {searching && result === undefined ? <span role="status">Finding actors…</span> : null}
          {result && !result.options ? <span role="status">Actor search unavailable.</span> : null}
        </label>
        <label className="operator-field">
          <span>Actor</span>
          <Picker
            label="Activity actor"
            value={actor}
            onChange={(value) => {
              setActor(value);
              setSelection(choices.get(value));
            }}
            options={[...choices.values()]}
          />
        </label>
        <label className="operator-field">
          <span>Action</span>
          <Picker
            label="Activity action"
            value={action}
            onChange={(choice) => setAction(choice as ActivityAction | 'audit' | '')}
            options={[
              { value: 'audit', label: 'Audit events' },
              { value: '', label: 'All actions' },
              ...actions.map((value) => ({ value, label: stateWord(value) })),
            ]}
          />
        </label>
        <label className="operator-field">
          <span>{ENTRY_CHANNEL_LABEL}</span>
          <Picker
            label={ENTRY_CHANNEL_LABEL}
            value={channel}
            onChange={(choice) => setChannel(choice as ActivityChannel | '')}
            options={[
              { value: '', label: 'All channels' },
              ...Object.entries(CHANNELS).map(([value, label]) => ({ value, label })),
            ]}
          />
        </label>
        <label className="operator-field">
          <span>{REQUEST_RESULT_LABEL}</span>
          <Picker
            label={REQUEST_RESULT_LABEL}
            value={outcome}
            onChange={(choice) => setOutcome(choice as ActivityResult | '')}
            options={[
              { value: '', label: 'All results' },
              ...Object.entries(OUTCOMES).map(([value, { label }]) => ({ value, label })),
            ]}
          />
        </label>
        <label className="operator-field">
          <span>Recorded from (SGT)</span>
          <Input
            ref={fromInput}
            type="datetime-local"
            value={from}
            aria-invalid={rangeInvalid}
            aria-describedby={rangeDescribedBy}
            onChange={(event) => setFrom(event.target.value)}
          />
        </label>
        <label className="operator-field">
          <span>Recorded before (SGT)</span>
          <Input
            type="datetime-local"
            value={before}
            aria-invalid={rangeInvalid}
            aria-describedby={rangeDescribedBy}
            onChange={(event) => setBefore(event.target.value)}
          />
        </label>
        <Button type="submit" icon={<IconSearchOutline16 />}>
          Apply filters
        </Button>
        {rangeError === undefined ? null : (
          <p id={rangeErrorId} className="operator-failure" role="alert">
            {rangeError}
          </p>
        )}
      </form>
      {filters.action === 'audit' ? (
        <p>Audit events hides successful reads. Choose All actions to include them.</p>
      ) : null}
      <p className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {resultStatus}
      </p>
      <ActivityRecords
        key={filterKey}
        client={client}
        filters={filters}
        onItemsLoaded={rememberActors}
        onAccessDenied={clearActorData}
        onStatusChange={setResultStatus}
      />
    </section>
  );
}

function ActivityRecords({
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
  const records = useRecords(load, { retainOnError: false });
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
    <>
      <RecordControls
        {...records}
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
      <FailureNotice failure={records.error} />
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
          <tr key={row.id}>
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
            <TableCell mono>{'code' in row.outcome ? row.outcome.code : row.http_status}</TableCell>
            <TableCell mono>{row.request_id ?? 'Unknown'}</TableCell>
          </tr>
        ))}
      </Table>
    </>
  );
}
