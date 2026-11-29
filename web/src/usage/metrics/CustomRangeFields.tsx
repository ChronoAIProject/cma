import type { Ref } from 'react';
import { Input } from '../../ui/Input';
import type { Selection } from './model';

function localInput(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return '';
  return new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
}

function utcValue(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? '' : date.toISOString();
}

export function CustomRangeFields({
  draft,
  update,
  fromInput,
  errorId,
}: {
  readonly draft: Selection;
  readonly update: (value: Selection) => void;
  readonly fromInput: Ref<HTMLInputElement>;
  readonly errorId?: string;
}) {
  if (draft.range !== 'custom') return null;
  const invalid = errorId ? true : undefined;
  return (
    <>
      <label className="usage-filter-field">
        <span>From (local time)</span>
        <Input
          ref={fromInput}
          placement="usage-filter-control"
          aria-label="Usage range from"
          aria-invalid={invalid}
          aria-describedby={errorId}
          type="datetime-local"
          required
          value={localInput(draft.from)}
          onChange={(event) => update({ ...draft, from: utcValue(event.target.value) })}
        />
      </label>
      <label className="usage-filter-field">
        <span>To (local time)</span>
        <Input
          placement="usage-filter-control"
          aria-label="Usage range to"
          aria-invalid={invalid}
          aria-describedby={errorId}
          type="datetime-local"
          required
          value={localInput(draft.to)}
          onChange={(event) => update({ ...draft, to: utcValue(event.target.value) })}
        />
      </label>
    </>
  );
}
