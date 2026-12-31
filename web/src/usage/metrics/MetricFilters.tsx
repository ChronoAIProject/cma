import { focusTarget } from '../../ui/focus';
import { Form } from '../../ui/Form';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import type { UsageMetricReport } from '@cma/client';
import { useMetricFilterDraft } from './useMetricFilterDraft';
import { CustomRangeFields, invalidLocalBoundary } from './CustomRangeFields';
import { Button } from '../../ui/Button';
import { Input } from '../../ui/Input';
import { Picker } from '../../ui/Picker';
import { ReportSelector } from './ReportSelector';
import { defaultSelection, metricQuery, type Range, type Selection } from '../../data/usage/model';
import type { MetricsClient } from '../../api/usage';
import { OpsMetricFilters } from './OpsMetricFilters';
import styles from './MetricFilters.module.css';

interface MetricFilterProps {
  readonly api: MetricsClient;
  readonly selection: Selection;
  readonly admin: boolean;
  readonly active: boolean;
  readonly onApply: (value: Selection) => void;
  readonly agentPicker?: (draft: Selection, update: (value: Selection) => void) => ReactNode;
  readonly sandboxReport?: UsageMetricReport;
  readonly selectionUnavailable?: boolean;
}

export function MetricFilters(props: MetricFilterProps) {
  if (props.admin) return <OpsMetricFilters {...props} />;
  return <PersonalFilters {...props} />;
}

function PersonalFilters({
  api,
  selection,
  active,
  onApply,
  agentPicker,
  sandboxReport,
  selectionUnavailable = false,
}: MetricFilterProps) {
  const { draft, invalidSubmit, fromInput, toInput, rejectSubmit, changed, update } =
    useMetricFilterDraft(selection, false);
  const errorId = useId();
  const filtersId = useId();
  const [expanded, setExpanded] = useState(Boolean(selection.sandbox || selection.agent));
  const agentField = useRef<HTMLDivElement>(null);
  // A new report removes the old choices until ownership is confirmed again.
  useLayoutEffect(() => {
    const field = agentField.current;
    if (field && field === document.activeElement && sandboxReport) {
      const disclosure = field.querySelector<HTMLButtonElement>('button[aria-expanded]');
      focusTarget(disclosure, { preventScroll: true });
    }
  }, [sandboxReport]);
  const lastApplied = useRef('');
  const extraCount = [draft.sandbox, draft.agent].filter(Boolean).length;
  const searchId = useId();
  const searchHintId = `${searchId}-hint`;
  const searchErrorId = `${searchId}-error`;
  const searchError =
    draft.search.length > 128 ? 'Sandbox name or ID prefix must be 128 characters or fewer.' : '';
  const custom = draft.range === 'custom';
  const invalidBoundary = invalidLocalBoundary(draft.from) || invalidLocalBoundary(draft.to);
  const complete = !custom || (!!draft.from && !!draft.to && !invalidBoundary);
  let error = '';
  if (custom && !invalidBoundary && (complete || selection.range === 'custom')) {
    try {
      metricQuery(draft, false);
    } catch (failure) {
      error = failure instanceof Error ? failure.message : 'Invalid range.';
    }
  }

  useEffect(() => {
    if (!changed) {
      lastApplied.current = '';
      return;
    }
    if (!active || !complete || error || searchError) return;
    const next: Selection = {
      ...draft,
      owner: '',
      status: '',
      runtime: '',
      agent: draft.sandbox ? draft.agent : '',
    };
    const key = JSON.stringify(next);
    if (lastApplied.current === key) return;
    const commit = () => {
      lastApplied.current = key;
      if (
        next.sandbox === selection.sandbox &&
        next.agent !== selection.agent &&
        agentField.current?.contains(document.activeElement)
      ) {
        focusTarget(agentField.current, { preventScroll: true });
      }
      onApply(next);
    };
    const selected =
      draft.sandbox !== selection.sandbox ||
      draft.agent !== selection.agent ||
      (!custom && (draft.range !== selection.range || draft.search === selection.search));
    if (selected) {
      commit();
      return;
    }
    const timer = setTimeout(commit, 350);
    return () => clearTimeout(timer);
  }, [active, changed, complete, custom, draft, error, onApply, searchError, selection]);

  return (
    <Form
      invalidSubmit={invalidSubmit}
      className={`usage-metric-filters ${styles.filters}`}
      data-range={draft.range}
      data-admin="false"
      data-agent={!!agentPicker}
      aria-label="Usage filters"
      onSubmit={(event) => {
        event.preventDefault();
        if (searchError || error || !complete) rejectSubmit();
      }}
    >
      <div className="usage-filter-field">
        <label className={`usage-filter-label ${styles.header}`} htmlFor={searchId}>
          Sandbox name or ID
        </label>
        <span className="sr-only" id={searchHintId}>
          Open Sandbox details to copy the ID.
        </span>
        <Input
          id={searchId}
          aria-label="Sandbox name or ID starts with"
          aria-invalid={searchError ? true : undefined}
          aria-describedby={searchError ? `${searchHintId} ${searchErrorId}` : searchHintId}
          placement="usage-filter-control"
          type="search"
          placeholder="Starts with…"
          value={draft.search}
          onChange={(event) => {
            const search = event.target.value;
            update((current) => ({ ...current, search }));
          }}
        />
      </div>
      <label className="usage-filter-field">
        <span className={styles.header}>Time range</span>
        <Picker
          placement="usage-filter-control"
          label="Usage time range"
          value={draft.range}
          options={[
            { value: '1h', label: 'Last hour' },
            { value: '24h', label: 'Last 24 hours' },
            { value: '7d', label: 'Last 7 days' },
            { value: '30d', label: 'Last 30 days' },
            { value: 'custom', label: 'Custom (up to 30 days)' },
          ]}
          onChange={(range: Range) => update((current) => ({ ...current, range }))}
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
        <ReportSelector
          api={api}
          selection={selection}
          admin={false}
          active={active}
          kind="sandbox"
          value={draft.sandbox}
          selectedReport={sandboxReport}
          unavailable={selectionUnavailable && draft.sandbox === selection.sandbox}
          onChange={(sandbox) => update((current) => ({ ...current, sandbox, agent: '' }))}
        />
        {agentPicker && (
          <div
            ref={agentField}
            className={styles.agent}
            role="group"
            aria-label="Agent filter"
            tabIndex={-1}
          >
            {agentPicker(draft, update)}
          </div>
        )}
      </div>
      <div className={styles.clear}>
        <Button
          onClick={() => {
            const next = { ...defaultSelection, sort: selection.sort, order: selection.order };
            update(selection);
            lastApplied.current = '';
            onApply(next);
          }}
        >
          Clear filters
        </Button>
      </div>
      <CustomRangeFields
        draft={draft}
        update={update}
        fromInput={fromInput}
        toInput={toInput}
        errorId={error ? errorId : undefined}
      />
      {searchError && (
        <AsyncStatus
          as="p"
          live="assertive"
          className="usage-filter-range-error"
          id={searchErrorId}
        >
          {searchError}
        </AsyncStatus>
      )}
      {error && (
        <AsyncStatus as="p" live="assertive" className="usage-filter-range-error" id={errorId}>
          {error}
        </AsyncStatus>
      )}
    </Form>
  );
}
