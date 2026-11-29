import { useId, useLayoutEffect, useRef, useState } from 'react';
import { metricQuery, type Selection } from './model';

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
  if (stored.selection !== selection) setStored(initial);
  const { draft, error } = stored.selection === selection ? stored : initial;
  const fromInput = useRef<HTMLInputElement>(null);
  const errorId = useId();
  useLayoutEffect(() => {
    // Attach the description before moving focus so assistive technology can read it.
    if (error) fromInput.current?.focus();
  }, [error]);

  const changed = (Object.keys(selection) as (keyof Selection)[]).some(
    (field) => draft[field] !== selection[field],
  );
  return {
    draft,
    error: error?.message,
    errorId: error ? errorId : undefined,
    fromInput,
    changed,
    update(value: Selection) {
      setStored((previous) => ({
        selection,
        draft: value,
        error:
          previous.selection === selection && previous.error && rangeError(value, admin)
            ? previous.error
            : undefined,
      }));
    },
    validate(value: Selection) {
      const message = rangeError(value, admin);
      setStored((previous) => ({ ...previous, error: message ? { message } : undefined }));
      return !message;
    },
    clearError() {
      setStored((previous) => ({ ...previous, error: undefined }));
    },
  };
}
