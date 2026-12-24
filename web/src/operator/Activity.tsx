import { Picker } from '../ui/Picker';
import { useCallback, useEffect, useId, useRef, useState } from 'react';
import {
  type ActivityAction,
  type ActivityChannel,
  type ActivityResult,
  type ActivitySummary,
} from '@cma/client';
import { Button } from '../ui/Button';
import { AsyncStatus } from '../ui/AsyncStatus';
import { focusElement } from '../ui/focus/focusElement';
import { Input } from '../ui/Input';
import { IconSearchOutline16 } from '../ui/icons';
import { ActivityRecords, CHANNELS, actorLabel } from './ActivityRecords';
import { activityDateRangeError, type ActivityFilters } from './activityFilters';
import { OUTCOMES } from './activityResult';
import type { OperatorClient } from '../api/operator';
import { useActivityActors } from '../data/operator/reads';
import { stateWord } from '../vocabulary/states';

const ENTRY_CHANNEL_LABEL = 'Entry channel';
const REQUEST_RESULT_LABEL = 'Request result';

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
  const [selection, setSelection] = useState<ActorOption>();
  const [recent, setRecent] = useState<readonly ActorOption[]>([]);
  const clearActorData = useCallback(() => {
    setActor('');
    setSearch('');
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
  const [debounced, setDebounced] = useState('');
  useEffect(() => {
    if (!searching) return;
    const timer = setTimeout(() => setDebounced(text), 250);
    return () => clearTimeout(timer);
  }, [searching, text]);
  const directory = useActivityActors(client, text, searching && debounced === text);
  const actors =
    searching && debounced === text && directory.isSuccess
      ? (directory.data ?? []).map((person) => ({
          value: person.subject,
          label: person.display_name?.trim() || 'Name unavailable',
        }))
      : [];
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
  for (const option of text ? actors : recent) choices.set(option.value, option);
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
            focusElement(fromInput.current);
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
              setSearch(next);
            }}
          />
          {searching && (debounced !== text || directory.isPending) ? (
            <AsyncStatus as="span" live="polite">
              Finding actors…
            </AsyncStatus>
          ) : null}
          {searching && debounced === text && directory.isError ? (
            <AsyncStatus as="span" live="polite">
              Actor search unavailable.
            </AsyncStatus>
          ) : null}
        </label>
        <label className="operator-field operator-activity-actor">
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
        <Button
          type="submit"
          variant="primary"
          placement="operator-filter-submit"
          icon={<IconSearchOutline16 />}
        >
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
      <AsyncStatus as="p" className="sr-only" live="polite" aria-atomic="true">
        {resultStatus}
      </AsyncStatus>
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
