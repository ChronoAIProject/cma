import { useMemo, type RefObject } from 'react';
import type { AgentResourceState } from '../controllerTypes';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import { useControlStatus } from './controlStatus';
import { StopObservation } from './stopObservation';

export function useStopObservation(
  session: AgentV2Session | undefined,
  binding: ConversationState['responseBinding'],
  state: RefObject<AgentResourceState>,
  onIdentityChange: (error: unknown) => boolean,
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
          return (
            control?.commandId === receipt.commandId &&
            control.responseId === receipt.responseId &&
            control.body.turn_sequence === receipt.turnSequence &&
            control.body.command.type === 'cancel'
          );
        } catch {
          // The identity epoch may expire while a replay hint is pending.
          return false;
        }
      }),
    [state],
  );
  return { controlStatus: useControlStatus(session, binding, onIdentityChange, stop), stop };
}
