import { useCallback, useId, useLayoutEffect, useRef, useState } from 'react';
import type { ActionOutcome, ActionState, AsyncActionHandle, AsyncActionOptions } from './types';

type Operation = 'execute' | 'reconcile';

type Snapshot = { readonly state: ActionState; readonly sequence: number };

const initial: Snapshot = { state: { phase: 'idle' }, sequence: 0 };

function actionIsUnknown(state: ActionState): boolean {
  return state.phase === 'settled' && state.outcome.kind === 'unknown';
}

export function useAsyncAction(options: AsyncActionOptions): AsyncActionHandle {
  const id = useId();
  const [{ state, sequence }, setSnapshot] = useState(initial);
  const latest = useRef(initial);
  const committed = useRef<AsyncActionOptions | undefined>(undefined);

  useLayoutEffect(() => {
    committed.current = options;
    return () => {
      committed.current = undefined;
    };
  }, [options]);

  const invoke = useCallback(async (operation: Operation) => {
    const current = latest.current;
    const selected = committed.current;
    if (!selected || current.state.phase === 'pending') return;

    const unknown = actionIsUnknown(current.state);
    const perform =
      operation === 'execute'
        ? selected.availability.allowed && !unknown
          ? selected.execute
          : undefined
        : unknown
          ? selected.reconcile
          : undefined;
    if (!perform) return;

    // Reentrant entry points consult the latch before React commits the busy render.
    const pending: Snapshot = {
      state: { phase: 'pending', operation },
      sequence: current.sequence + 1,
    };
    latest.current = pending;
    setSnapshot(pending);
    const settle = (outcome: ActionOutcome) => {
      const next: Snapshot = {
        state: { phase: 'settled', outcome },
        sequence: pending.sequence,
      };
      latest.current = next;
      if (committed.current) setSnapshot(next);
    };

    try {
      settle(await perform());
    } catch (error) {
      try {
        selected.reportUnexpectedError(error);
      } finally {
        settle({ kind: 'unknown', message: selected.unknownMessage });
      }
    }
  }, []);

  const run = useCallback(() => invoke('execute'), [invoke]);
  const reconcile = useCallback(() => invoke('reconcile'), [invoke]);
  const busy = state.phase === 'pending';
  const unknown = actionIsUnknown(state);

  return {
    state,
    eventKey: `${id}:${sequence}`,
    busy,
    availability: options.availability,
    pendingLabel: options.pendingLabel,
    canRun: !busy && !unknown && options.availability.allowed,
    canReconcile: !busy && unknown && options.reconcile !== undefined,
    run,
    reconcile,
  };
}
