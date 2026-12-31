import { useCallback, useEffect, useId, type RefObject } from 'react';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { Input } from '../../ui/Input';
import type { Selection } from '../../data/usage/model';
import type { DraftUpdater } from './useMetricFilterDraft';

const LOCAL_DATE_TIME = /^(\d{4,6})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,3}))?)?$/;

function pad(value: number, width = 2): string {
  return String(value).padStart(width, '0');
}

export function localDateTimeInput(
  value: string,
  precision: 'minute' | 'second' = 'minute',
): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return '';
  const year = date.getFullYear();
  if (year < 1) return '';
  const minute = `${pad(year, 4)}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
  return precision === 'second' ? `${minute}:${pad(date.getSeconds())}` : minute;
}

export function utcDateTimeValue(value: string): string {
  const trimmed = value.trim();
  if (!trimmed) return '';
  const match = LOCAL_DATE_TIME.exec(trimmed);
  if (match) {
    const year = Number(match[1]);
    const month = Number(match[2]);
    const day = Number(match[3]);
    const hour = Number(match[4]);
    const minute = Number(match[5]);
    const second = match[6] ? Number(match[6]) : 0;
    const millisecond = match[7] ? Number(match[7].padEnd(3, '0')) : 0;
    if (hour > 23 || minute > 59 || second > 59) return '';
    const date = new Date(2000, 0, 1, hour, minute, second, millisecond);
    date.setFullYear(year, month - 1, day);
    if (
      Number.isNaN(date.getTime()) ||
      date.getFullYear() !== year ||
      date.getMonth() !== month - 1 ||
      date.getDate() !== day ||
      date.getHours() !== hour ||
      date.getMinutes() !== minute ||
      date.getSeconds() !== second ||
      date.getMilliseconds() !== millisecond
    ) {
      return '';
    }
    return date.toISOString();
  }
  const date = new Date(trimmed);
  return Number.isNaN(date.getTime()) ? '' : date.toISOString();
}

export function invalidLocalBoundary(value: string): boolean {
  return LOCAL_DATE_TIME.test(value) && !utcDateTimeValue(value);
}

function displayedBoundary(value: string): string {
  return invalidLocalBoundary(value) ? value : localDateTimeInput(value);
}

export function syncedRangeValue(currentValue: string, domValue: string): string {
  if (!domValue) return currentValue;
  if (displayedBoundary(currentValue) === domValue) return currentValue;
  return utcDateTimeValue(domValue) || domValue;
}

export function CustomRangeFields({
  draft,
  update,
  fromInput,
  toInput,
  errorId,
}: {
  readonly draft: Selection;
  readonly update: (next: DraftUpdater) => void;
  readonly fromInput: RefObject<HTMLInputElement | null>;
  readonly toInput: RefObject<HTMLInputElement | null>;
  readonly errorId?: string;
}) {
  const commit = useCallback(
    (field: 'from' | 'to', rawValue: string) => {
      const nextValue = utcDateTimeValue(rawValue) || rawValue;
      const fromDomValue = fromInput.current?.value ?? '';
      const toDomValue = toInput.current?.value ?? '';
      update((current) => {
        const from = field === 'from' ? nextValue : syncedRangeValue(current.from, fromDomValue);
        const to = field === 'to' ? nextValue : syncedRangeValue(current.to, toDomValue);
        if (current.from === from && current.to === to) return current;
        return { ...current, from, to };
      });
    },
    [fromInput, toInput, update],
  );

  useEffect(() => {
    if (draft.range !== 'custom') return;
    const fromNode = fromInput.current;
    const toNode = toInput.current;
    if (!fromNode && !toNode) return;
    // Native change listeners still run when a browser/tool sets .value directly
    // and React's synthetic onChange value tracker suppresses the event.
    const onFromChange = () => commit('from', fromNode?.value ?? '');
    const onToChange = () => commit('to', toNode?.value ?? '');
    fromNode?.addEventListener('change', onFromChange);
    toNode?.addEventListener('change', onToChange);
    return () => {
      fromNode?.removeEventListener('change', onFromChange);
      toNode?.removeEventListener('change', onToChange);
    };
  }, [commit, draft.range, fromInput, toInput]);

  const boundaryErrorId = useId();
  if (draft.range !== 'custom') return null;
  const fromError = invalidLocalBoundary(draft.from) ? `${boundaryErrorId}-from` : undefined;
  const toError = invalidLocalBoundary(draft.to) ? `${boundaryErrorId}-to` : undefined;
  const boundaryError = 'This time does not exist in your time zone. Choose another time.';
  return (
    <>
      <label className="usage-filter-field">
        <span>From (local time)</span>
        <Input
          ref={fromInput}
          placement="usage-filter-control"
          aria-label="Usage range from"
          aria-invalid={fromError || errorId ? true : undefined}
          aria-describedby={fromError ?? errorId}
          type="datetime-local"
          required
          value={displayedBoundary(draft.from)}
          onChange={(event) => commit('from', event.currentTarget.value)}
          onInput={(event) => commit('from', event.currentTarget.value)}
          onBlur={(event) => {
            const value = event.currentTarget.value;
            if (value && value !== displayedBoundary(draft.from)) commit('from', value);
          }}
        />
        {fromError && (
          <AsyncStatus
            as="span"
            live="assertive"
            className="usage-filter-range-error"
            id={fromError}
          >
            {boundaryError}
          </AsyncStatus>
        )}
      </label>
      <label className="usage-filter-field">
        <span>To (local time)</span>
        <Input
          ref={toInput}
          placement="usage-filter-control"
          aria-label="Usage range to"
          aria-invalid={toError || errorId ? true : undefined}
          aria-describedby={toError ?? errorId}
          type="datetime-local"
          required
          value={displayedBoundary(draft.to)}
          onChange={(event) => commit('to', event.currentTarget.value)}
          onInput={(event) => commit('to', event.currentTarget.value)}
          onBlur={(event) => {
            const value = event.currentTarget.value;
            if (value && value !== displayedBoundary(draft.to)) commit('to', value);
          }}
        />
        {toError && (
          <AsyncStatus as="span" live="assertive" className="usage-filter-range-error" id={toError}>
            {boundaryError}
          </AsyncStatus>
        )}
      </label>
    </>
  );
}
