import { Form } from '../../ui/Form';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { useId, type ReactNode } from 'react';
import type { UsageMetricReport } from '@cma/client';
import { useMetricFilterDraft } from './useMetricFilterDraft';
import { CustomRangeFields } from './CustomRangeFields';
import { Button } from '../../ui/Button';
import { Input } from '../../ui/Input';
import { Picker } from '../../ui/Picker';
import { ReportSelector } from './ReportSelector';
import { statusOptions, type MetricsClient, type Range, type Selection } from './model';

export function MetricFilters({
  api,
  selection,
  admin,
  active,
  onApply,
  agentPicker,
  sandboxReport,
  selectionUnavailable = false,
}: {
  readonly api: MetricsClient;
  readonly selection: Selection;
  readonly admin: boolean;
  readonly active: boolean;
  readonly onApply: (value: Selection) => void;
  readonly agentPicker?: (draft: Selection, update: (value: Selection) => void) => ReactNode;
  readonly sandboxReport?: UsageMetricReport;
  readonly selectionUnavailable?: boolean;
}) {
  const {
    draft,
    invalidSubmit,
    error,
    errorId,
    fromInput,
    toInput,
    rejectSubmit,
    changed,
    update,
    resolveDraft,
    validate,
  } = useMetricFilterDraft(selection, admin);
  const searchId = useId();
  const searchHintId = `${searchId}-hint`;
  const searchErrorId = `${searchId}-error`;
  const searchError =
    draft.search.length > 128 ? 'Sandbox name or ID prefix must be 128 characters or fewer.' : '';
  return (
    <Form
      invalidSubmit={invalidSubmit}
      className="usage-metric-filters"
      data-range={draft.range}
      data-admin={admin}
      aria-label="Usage filters"
      onSubmit={(event) => {
        event.preventDefault();
        if (searchError) {
          rejectSubmit();
          return;
        }
        const next = resolveDraft();
        if (validate(next)) onApply(next);
      }}
    >
      <label className="usage-filter-field">
        <span>Time range</span>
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
      <CustomRangeFields
        draft={draft}
        update={update}
        fromInput={fromInput}
        toInput={toInput}
        errorId={errorId}
      />
      {admin && (
        <div className="usage-filter-discovery">
          <ReportSelector
            api={api}
            selection={selection}
            admin
            active={active}
            kind="owner"
            value={draft.owner}
            onChange={(owner) =>
              update((current) => ({ ...current, owner, sandbox: '', agent: '' }))
            }
          />
        </div>
      )}
      {admin && (
        <label className="usage-filter-field">
          <span>Status</span>
          <Picker
            placement="usage-filter-control"
            label="Usage Sandbox status"
            value={draft.status}
            options={[{ value: '', label: 'Any status' }, ...statusOptions]}
            onChange={(status) => update((current) => ({ ...current, status }))}
          />
        </label>
      )}
      {admin && (
        <label className="usage-filter-field">
          <span>Runtime version</span>
          <Input
            placement="usage-filter-control"
            aria-label="Usage runtime version"
            value={draft.runtime}
            maxLength={255}
            onChange={(event) => {
              const runtime = event.target.value;
              update((current) => ({ ...current, runtime }));
            }}
          />
        </label>
      )}
      <div className="usage-filter-field">
        <label className="usage-filter-label" htmlFor={searchId}>
          Sandbox name or ID starts with
        </label>
        <span className="usage-filter-label" id={searchHintId}>
          Copy the ID below the Sandbox name.
        </span>
        <Input
          id={searchId}
          aria-invalid={searchError ? true : undefined}
          aria-describedby={searchError ? `${searchHintId} ${searchErrorId}` : searchHintId}
          placement="usage-filter-control"
          type="search"
          value={draft.search}
          onChange={(event) => {
            const search = event.target.value;
            update((current) => ({ ...current, search }));
          }}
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
      </div>
      <div className="usage-filter-discovery">
        <ReportSelector
          api={api}
          selection={{ ...selection, owner: draft.owner }}
          admin={admin}
          active={active}
          kind="sandbox"
          value={draft.sandbox}
          selectedReport={sandboxReport}
          unavailable={selectionUnavailable && draft.sandbox === selection.sandbox}
          onChange={(sandbox) => update((current) => ({ ...current, sandbox, agent: '' }))}
        />
      </div>
      {agentPicker && <div className="usage-filter-agent">{agentPicker(draft, update)}</div>}
      <div className="usage-filter-submit">
        <Button
          variant="primary"
          type="submit"
          placement="usage-filter-apply"
          aria-label="Apply usage filters"
        >
          Apply filters
        </Button>
      </div>
      {changed && (
        <AsyncStatus as="p" live="polite" className="usage-filter-notice">
          Changes apply when you select Apply filters.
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
