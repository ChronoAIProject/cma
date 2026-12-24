import { useLayoutEffect, useMemo, useRef, type RefObject } from 'react';
import type { AgentCommand, AgentResourceState } from '../controllerTypes';
import { savedStop } from '../live/savedStop';
import type { LiveAgent } from '../live/LiveAgent';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import type { ControlRecord } from './controlRecord';
import { useControlStatus } from './controlStatus';
import { checkStop, serverRetryAt } from './controls';
import { StopObservation } from './stopObservation';

/** Follows a saved Stop on the server and reports what it finds to `live`. */
export function useStopObservation(
  live: LiveAgent,
  session: AgentV2Session | undefined,
  binding: ConversationState['responseBinding'],
  state: RefObject<AgentResourceState>,
  onIdentityChange: (error: unknown) => boolean,
  pending?: AgentCommand,
) {
  const stop = useMemo(
    () =>
      new StopObservation((receipt) => {
        const current = state.current;
        if (
          current.status !== 'ready' ||
          current.v2?.journal !== receipt.journal ||
          current.conversation.activeRunId === undefined
        )
          return false;
        const target = current.conversation.responseBinding;
        if (
          target?.responseId !== receipt.responseId ||
          target.turnSequence !== receipt.turnSequence
        )
          return false;
        try {
          const control = receipt.journal.readControl();
          if (
            control?.commandId === receipt.commandId &&
            control.responseId === receipt.responseId &&
            control.body.turn_sequence === receipt.turnSequence &&
            control.body.command.type === 'cancel'
          )
            return true;
          const pair = receipt.journal.interruption.read();
          return (
            pair?.receipt?.controlId === receipt.commandId &&
            pair.responseId === receipt.responseId &&
            pair.body.turn_sequence === receipt.turnSequence
          );
        } catch {
          // The identity epoch may expire while a replay hint is pending.
          return false;
        }
      }),
    [state],
  );
  const { notice } = useControlStatus(session, binding, onIdentityChange, stop, live.report);
  useSavedStopCheck(live, session, onIdentityChange, pending === undefined);
  return { controlNotice: notice, stop };
}

/** A Stop saved before this view opened is looked up once. This never submits it. */
function useSavedStopCheck(
  live: LiveAgent,
  session: AgentV2Session | undefined,
  onIdentityChange: (error: unknown) => boolean,
  idle: boolean,
) {
  const unchecked = useRef<ControlRecord>(undefined);
  useLayoutEffect(() => {
    unchecked.current = session && unansweredStop(session);
  }, [session]);
  useLayoutEffect(() => {
    const control = unchecked.current;
    if (!idle || !session || !control) return;
    const target = { turn: String(control.body.turn_sequence), responseId: control.responseId };
    const controller = new AbortController();
    const { signal } = controller;
    const end = live.requestStop({ type: 'continued', target, action: 'check' });
    const check = async () => {
      let retryAt: number | undefined;
      try {
        await checkStop(session, control, { signal, timeoutMs: 5000, automatic: true });
      } catch (error: unknown) {
        if (!signal.aborted) {
          onIdentityChange(error);
          retryAt = serverRetryAt(error);
        }
      }
      if (!signal.aborted) unchecked.current = undefined;
      end({ saved: savedStop(session.journal.saved, target), retryAt });
    };
    void check();
    return () => controller.abort();
  }, [live, session, onIdentityChange, idle]);
}

function unansweredStop(session: AgentV2Session): ControlRecord | undefined {
  try {
    const control = session.journal.readControl();
    return control?.commandId === null && control.body.command.type === 'cancel'
      ? control
      : undefined;
  } catch {
    // The session may already belong to a revoked identity.
    return undefined;
  }
}
