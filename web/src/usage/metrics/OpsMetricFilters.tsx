import { Form } from '../../ui/Form';
import { useEffect, useId, useRef, useState } from 'react';
import styles from './OpsMetricFilters.module.css';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { useMetricFilterDraft } from './useMetricFilterDraft';
import { CustomRangeFields, invalidLocalBoundary } from './CustomRangeFields';
import { Button } from '../../ui/Button';
import { Picker } from '../../ui/Picker';
import { FilterOptionPicker } from './FilterOptionPicker';
import {
  defaultSelection,
  metricQuery,
  statusOptions,
  type Range,
  type Selection,
} from '../../data/usage/model';
import type { MetricsClient } from '../../api/usage';

export function OpsMetricFilters({
  api,
  selection,
  active,
  onApply,
}: {
  readonly api: MetricsClient;
  readonly selection: Selection;
  readonly active: boolean;
  readonly onApply: (value: Selection) => void;
}) {
  const {
    draft,
    fromInput,
    toInput,
    changed,
    invalidSubmit,
    rejectSubmit,
    update: updateDraft,
    clearError,
  } = useMetricFilterDraft(selection, true);
  const validationId = useId();
  const lastApplied = useRef('');
  const custom = draft.range === 'custom';
  const complete =
    !custom ||
    (draft.from &&
      draft.to &&
      !invalidLocalBoundary(draft.from) &&
      !invalidLocalBoundary(draft.to));
  let error = '';
  if (custom && (complete || (selection.range === 'custom' && (!draft.from || !draft.to)))) {
    try {
      metricQuery(draft, true);
    } catch (failure) {
      error = failure instanceof Error ? failure.message : 'Invalid range.';
    }
  }
  useEffect(() => {
    if (!changed) {
      lastApplied.current = '';
      return;
    }
    if (!active || !complete || error) return;
    const next = { ...draft, search: '', agent: '' };
    const key = JSON.stringify(next);
    if (lastApplied.current === key) return;
    const commit = () => {
      lastApplied.current = key;
      onApply(next);
    };
    if (
      !custom ||
      draft.owner !== selection.owner ||
      (draft.from === selection.from && draft.to === selection.to)
    ) {
      commit();
      return;
    }
    const timer = setTimeout(commit, 350);
    return () => clearTimeout(timer);
  }, [
    active,
    changed,
    complete,
    custom,
    draft,
    error,
    onApply,
    selection.from,
    selection.owner,
    selection.to,
  ]);
  const update = (next: Partial<Selection>) => {
    // A partially edited date must never leave controls targeting the previous owner.
    if (next.owner !== undefined && (!complete || error)) {
      updateDraft({ ...selection, ...next, range: '24h', from: '', to: '' });
    } else updateDraft((current) => ({ ...current, ...next }));
  };
  const [expanded, setExpanded] = useState(false);
  const filtersId = useId();
  const extraCount = [draft.status, draft.runtime, draft.sandbox].filter(Boolean).length;
  return (
    <Form
      invalidSubmit={invalidSubmit}
      className={`usage-metric-filters ${styles.filters}`}
      data-range={draft.range}
      data-admin="true"
      data-dropdowns="true"
      aria-label="Usage filters"
      onSubmit={(event) => {
        event.preventDefault();
        if (error || !complete) rejectSubmit();
      }}
    >
      <FilterOptionPicker
        api={api}
        kind="owner"
        value={draft.owner}
        active={active}
        onChange={(owner) => update({ owner, sandbox: '', agent: '' })}
      />
      <label className="usage-filter-field">
        <span>Time range</span>
        <Picker
          placement="usage-filter-control"
          label="Usage time range"
          value={draft.range}
          searchable
          options={[
            { value: '1h', label: 'Last hour' },
            { value: '24h', label: 'Last 24 hours' },
            { value: '7d', label: 'Last 7 days' },
            { value: '30d', label: 'Last 30 days' },
            { value: 'custom', label: 'Custom (up to 30 days)' },
          ]}
          onChange={(range: Range) => update({ range })}
        />
      </label>
      <div className={styles.toggle}>
        <Button
          size="sm"
          aria-expanded={expanded}
          aria-controls={filtersId}
          onClick={() => setExpanded(!expanded)}
        >
          {expanded ? 'Fewer filters' : 'More filters'}
          {extraCount > 0 ? ` (${extraCount})` : ''}
        </Button>
      </div>
      <div className={styles.additional} id={filtersId} data-open={expanded}>
        <label className="usage-filter-field">
          <span>Status</span>
          <Picker
            placement="usage-filter-control"
            label="Usage Sandbox status"
            value={draft.status}
            searchable
            options={[{ value: '', label: 'Any status' }, ...statusOptions]}
            onChange={(status) => update({ status })}
          />
        </label>
        <FilterOptionPicker
          api={api}
          kind="runtime"
          value={draft.runtime}
          active={active}
          onChange={(runtime) => update({ runtime })}
        />
        <FilterOptionPicker
          key={draft.owner}
          api={api}
          kind="sandbox"
          owner={draft.owner || undefined}
          value={draft.sandbox}
          active={active}
          onChange={(sandbox) => update({ sandbox, agent: '', search: '' })}
        />
      </div>
      <CustomRangeFields
        draft={draft}
        update={updateDraft}
        fromInput={fromInput}
        toInput={toInput}
        errorId={error ? validationId : undefined}
      />
      {selection.search && (
        <AsyncStatus as="p" live="polite">
          A saved search is active.
        </AsyncStatus>
      )}
      <Button
        variant="outline"
        placement="usage-filter-clear"
        onClick={() => {
          const next = { ...defaultSelection, sort: selection.sort, order: selection.order };
          clearError();
          updateDraft(selection);
          lastApplied.current = '';
          onApply(next);
        }}
      >
        Clear filters
      </Button>
      {error && (
        <AsyncStatus as="p" live="assertive" className="usage-filter-range-error" id={validationId}>
          {error}
        </AsyncStatus>
      )}
    </Form>
  );
}
