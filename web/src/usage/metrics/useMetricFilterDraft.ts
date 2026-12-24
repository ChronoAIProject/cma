import { useCallback, useId, useMemo, useRef, useState } from 'react';
import { metricQuery, type Selection } from '../../data/usage/model';
import { invalidLocalBoundary, syncedRangeValue } from './CustomRangeFields';

export type DraftUpdater = Selection | ((current: Selection) => Selection);

const filterFields: readonly (keyof Selection)[] = [
  'range',
  'from',
  'to',
  'owner',
  'status',
  'runtime',
  'search',
  'sandbox',
  'agent',
];

const selectionFields: readonly (keyof Selection)[] = [...filterFields, 'sort', 'order'];

function sameFilterSelection(left: Selection, right: Selection): boolean {
  return left === right || filterFields.every((field) => left[field] === right[field]);
}

function sameSelection(left: Selection, right: Selection): boolean {
  return left === right || selectionFields.every((field) => left[field] === right[field]);
}

function rangeError(value: Selection, admin: boolean) {
  try {
    metricQuery(value, admin);
    return '';
  } catch (failure) {
    return failure instanceof Error ? failure.message : 'Invalid range.';
  }
}

export function useMetricFilterDraft(selection: Selection, admin: boolean) {
  const initial = { selection, draft: selection, error: undefined };
  const [stored, setStored] = useState<{
    selection: Selection;
    draft: Selection;
    error?: { message?: string; field?: 'from' | 'to' };
  }>(initial);
  const sameFilters = sameFilterSelection(stored.selection, selection);
  if (!sameFilters) setStored(initial);
  const baseDraft = sameFilters ? stored.draft : selection;
  const draft = useMemo(
    () =>
      baseDraft.sort === selection.sort && baseDraft.order === selection.order
        ? baseDraft
        : { ...baseDraft, sort: selection.sort, order: selection.order },
    [baseDraft, selection.order, selection.sort],
  );
  const error = sameFilters ? stored.error : undefined;
  const fromInput = useRef<HTMLInputElement>(null);
  const toInput = useRef<HTMLInputElement>(null);
  const errorId = useId();
  const [invalidSubmit, setInvalidSubmit] = useState(0);
  const rejectSubmit = useCallback(() => setInvalidSubmit((attempt) => attempt + 1), []);

  const changed = selectionFields.some((field) => draft[field] !== selection[field]);

  const update = useCallback(
    (next: DraftUpdater) => {
      setStored((previous) => {
        const current = sameFilterSelection(previous.selection, selection)
          ? { ...previous.draft, sort: selection.sort, order: selection.order }
          : selection;
        const value = typeof next === 'function' ? next(current) : next;
        if (sameSelection(current, value) && sameSelection(previous.selection, selection)) {
          return previous;
        }
        const message =
          sameFilterSelection(previous.selection, selection) && previous.error?.message
            ? rangeError(value, admin)
            : undefined;
        return {
          selection,
          draft: value,
          error: message ? { message } : undefined,
        };
      });
    },
    [admin, selection],
  );

  const resolveDraft = useCallback(
    (override?: Partial<Selection>): Selection => {
      const fromDomValue = fromInput.current?.value ?? '';
      const toDomValue = toInput.current?.value ?? '';
      const base =
        draft.range === 'custom'
          ? {
              ...draft,
              from: syncedRangeValue(draft.from, fromDomValue),
              to: syncedRangeValue(draft.to, toDomValue),
            }
          : draft;
      return override ? { ...base, ...override } : base;
    },
    [draft],
  );

  const validate = useCallback(
    (value: Selection) => {
      const field =
        value.range === 'custom'
          ? (['from', 'to'] as const).find((boundary) => invalidLocalBoundary(value[boundary]))
          : undefined;
      const message = field ? '' : rangeError(value, admin);
      setStored((previous) => {
        const current = sameFilterSelection(previous.selection, selection)
          ? { ...previous.draft, sort: selection.sort, order: selection.order }
          : selection;
        const nextDraft =
          value.range === 'custom' ? { ...current, from: value.from, to: value.to } : current;
        return {
          selection,
          draft: nextDraft,
          error: field ? { field } : message ? { message } : undefined,
        };
      });
      if (field || message) rejectSubmit();
      return !field && !message;
    },
    [admin, rejectSubmit, selection],
  );

  const clearError = useCallback(() => {
    setStored((previous) => ({ ...previous, error: undefined }));
  }, []);

  return {
    draft,
    invalidSubmit,
    error: error?.message,
    errorId: error?.message ? errorId : undefined,
    fromInput,
    toInput,
    rejectSubmit,
    changed,
    update,
    resolveDraft,
    validate,
    clearError,
  };
}
