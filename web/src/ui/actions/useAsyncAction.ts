import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import type { ActionOutcome, ActionState, AsyncActionHandle, AsyncActionOptions } from './types';

type Operation = 'execute' | 'reconcile';

const idle: ActionState = { phase: 'idle' };

function actionIsUnknown(state: ActionState): boolean {
  return state.phase === 'settled' && state.outcome.kind === 'unknown';
}

export function useAsyncAction(options: AsyncActionOptions): AsyncActionHandle {
  const [state, setState] = useState<ActionState>(idle);
  const currentState = useRef<ActionState>(idle);
  const committed = useRef<AsyncActionOptions | undefined>(undefined);

  useLayoutEffect(() => {
    committed.current = options;
    return () => {
      committed.current = undefined;
    };
  }, [options]);

  const invoke = useCallback(async (operation: Operation) => {
    const current = currentState.current;
    const selected = committed.current;
    if (!selected || current.phase === 'pending') return;

    const unknown = actionIsUnknown(current);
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
    const pending: ActionState = { phase: 'pending', operation };
    currentState.current = pending;
    setState(pending);
    const settle = (outcome: ActionOutcome) => {
      const next: ActionState = { phase: 'settled', outcome };
      currentState.current = next;
      if (committed.current) setState(next);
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
    busy,
    availability: options.availability,
    pendingLabel: options.pendingLabel,
    canRun: !busy && !unknown && options.availability.allowed,
    canReconcile: !busy && unknown && options.reconcile !== undefined,
    run,
    reconcile,
  };
}
