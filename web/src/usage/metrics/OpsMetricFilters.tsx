import { Form } from '../../ui/Form';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { useMetricFilterDraft } from './useMetricFilterDraft';
import { CustomRangeFields } from './CustomRangeFields';
import { Button } from '../../ui/Button';
import { Picker } from '../../ui/Picker';
import { FilterOptionPicker } from './FilterOptionPicker';
import {
  defaultSelection,
  statusOptions,
  type MetricsClient,
  type Range,
  type Selection,
} from './model';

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
    invalidSubmit,
    error,
    errorId,
    fromInput,
    toInput,
    changed,
    update: updateDraft,
    resolveDraft,
    validate,
    clearError,
  } = useMetricFilterDraft(selection, true);
  const update = (next: Partial<Selection>) => updateDraft((current) => ({ ...current, ...next }));
  return (
    <Form
      invalidSubmit={invalidSubmit}
      className="usage-metric-filters"
      data-range={draft.range}
      data-admin="true"
      data-dropdowns="true"
      aria-label="Usage filters"
      onSubmit={(event) => {
        event.preventDefault();
        const next = resolveDraft({ search: '', agent: '' });
        if (validate(next)) onApply(next);
      }}
    >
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
      <FilterOptionPicker
        api={api}
        kind="owner"
        value={draft.owner}
        active={active}
        onChange={(owner) => update({ owner, sandbox: '', agent: '' })}
      />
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
      <CustomRangeFields
        draft={draft}
        update={updateDraft}
        fromInput={fromInput}
        toInput={toInput}
        errorId={errorId}
      />
      {selection.search && (
        <AsyncStatus as="p" live="polite">
          This saved report has a legacy search. Choose a Sandbox and apply filters to replace it.
        </AsyncStatus>
      )}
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
      <Button
        variant="outline"
        placement="usage-filter-clear"
        onClick={() => {
          const next = { ...defaultSelection, sort: selection.sort, order: selection.order };
          clearError();
          updateDraft(next);
          onApply(next);
        }}
      >
        Clear filters
      </Button>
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
