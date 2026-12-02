import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from 'react';
import type { FieldValues, UseFormReturn } from 'react-hook-form';
import {
  registerNavigationGuard,
  type NavigationConfirmation,
  type NavigationTarget,
} from '../../routing/navigationGuard';
import { useDraftReloadWarning } from '../../routing/useDraftReloadWarning';
import type { createDraftsStore } from '../../state/drafts';
import { Button } from '../Button';
import { Modal } from '../Modal';

type DraftStore = ReturnType<typeof createDraftsStore>;

interface DraftOptions<Fields extends FieldValues> {
  readonly store: DraftStore;
  /** Include only fields that can be written to browser storage. */
  readonly select: (values: Fields) => object;
  readonly leaves?: (target: NavigationTarget) => boolean;
  readonly debounceMs?: number;
}

function draftKey(scope: string) {
  if (!scope.trim()) throw new Error('Form draft scope is required.');
  return `form:${scope}`;
}

/** Read once for a form keyed by its owner and scope, before passing defaults to useForm. */
export function formDraftDefaults<Fields extends FieldValues>(
  store: DraftStore,
  scope: string,
  initial: Fields,
  decode: (value: unknown) => Partial<Fields>,
): Fields {
  const raw = store.getState().byScope[draftKey(scope)];
  if (raw === undefined) return initial;
  try {
    return { ...initial, ...decode(JSON.parse(raw)) };
  } catch {
    console.warn('Could not restore a saved form draft.');
    return initial;
  }
}

export function useFormDraft<Fields extends FieldValues, Output extends FieldValues = Fields>(
  form: UseFormReturn<Fields, unknown, Output>,
  scope: string,
  { store, select, leaves, debounceMs = 300 }: DraftOptions<Fields>,
) {
  const key = draftKey(scope);
  const {
    subscribe,
    formState: { isDirty },
  } = form;
  const pendingSave = useRef<
    { timer: ReturnType<typeof setTimeout>; write: () => void } | undefined
  >(undefined);
  const [confirmation, setConfirmation] = useState<NavigationConfirmation>();

  const selectDraft = useEffectEvent((values: Fields) => JSON.stringify(select(values)));
  const leavesForm = useEffectEvent((target: NavigationTarget, from: URL) => {
    if (leaves) return leaves(target);
    const next = new URL(target.url, from);
    return (
      next.origin !== from.origin || next.pathname !== from.pathname || next.search !== from.search
    );
  });

  const cancelSave = useCallback(() => {
    clearTimeout(pendingSave.current?.timer);
    pendingSave.current = undefined;
  }, []);
  const flush = useCallback(() => {
    const pending = pendingSave.current;
    cancelSave();
    pending?.write();
  }, [cancelSave]);
  useEffect(() => {
    const unsubscribe = subscribe({
      formState: { values: true },
      callback: ({ values }) => {
        cancelSave();
        try {
          const raw = selectDraft(values);
          if (raw === store.getState().byScope[key]) return;
          pendingSave.current = {
            timer: setTimeout(flush, debounceMs),
            write: () => store.getState().save(key, raw),
          };
        } catch {
          console.warn('Could not prepare a form draft for saving.');
        }
      },
    });
    window.addEventListener('pagehide', flush);
    return () => {
      window.removeEventListener('pagehide', flush);
      unsubscribe();
      flush();
    };
  }, [subscribe, store, key, debounceMs, cancelSave, flush]);

  useLayoutEffect(() => {
    if (!isDirty) return;
    const from = new URL(window.location.href);
    return registerNavigationGuard({
      leaves: (target) => leavesForm(target, from),
      showConfirmation: setConfirmation,
      beforeLeave: flush,
    });
  }, [isDirty, key, store, flush]);

  useDraftReloadWarning(isDirty);
  return {
    /** Call after reset on a confirmed submit or explicit discard. */
    clearDraft: () => {
      cancelSave();
      store.getState().clear(key);
    },
    navigationPrompt: (
      <Modal
        open={confirmation !== undefined && isDirty}
        title="Leave without saving?"
        description="Your changes have not been submitted."
        onClose={() => confirmation?.stay()}
        footer={
          <>
            <Button onClick={() => confirmation?.stay()}>Stay</Button>
            <Button variant="primary" onClick={() => confirmation?.leave()}>
              Leave without saving
            </Button>
          </>
        }
      />
    ),
  };
}
