import { focusTarget } from '../../ui/focus';
import { useCallback, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { metricQuery, type Selection } from './model';
import { syncedRangeValue } from './CustomRangeFields';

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
    error?: { message: string };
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
  const searchInput = useRef<HTMLInputElement>(null);
  const searchFocusPending = useRef(false);
  const [searchFocusSeq, setSearchFocusSeq] = useState(0);
  const focusSearch = useCallback(() => {
    searchFocusPending.current = true;
    setSearchFocusSeq((seq) => seq + 1);
  }, []);
  const errorId = useId();
  useLayoutEffect(() => {
    // Attach the description before moving focus so assistive technology can read it.
    const target = searchFocusPending.current
      ? searchInput.current
      : error
        ? fromInput.current
        : null;
    searchFocusPending.current = false;
    if (target) focusTarget(target);
  }, [error, searchFocusSeq]);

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
        return {
          selection,
          draft: value,
          error:
            sameFilterSelection(previous.selection, selection) &&
            previous.error &&
            rangeError(value, admin)
              ? previous.error
              : undefined,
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
      const message = rangeError(value, admin);
      setStored((previous) => {
        const current = sameFilterSelection(previous.selection, selection)
          ? { ...previous.draft, sort: selection.sort, order: selection.order }
          : selection;
        const nextDraft =
          value.range === 'custom' ? { ...current, from: value.from, to: value.to } : current;
        return {
          selection,
          draft: nextDraft,
          error: message ? { message } : undefined,
        };
      });
      return !message;
    },
    [admin, selection],
  );

  const clearError = useCallback(() => {
    setStored((previous) => ({ ...previous, error: undefined }));
  }, []);

  return {
    draft,
    error: error?.message,
    errorId: error ? errorId : undefined,
    fromInput,
    toInput,
    searchInput,
    focusSearch,
    changed,
    update,
    resolveDraft,
    validate,
    clearError,
  };
}
