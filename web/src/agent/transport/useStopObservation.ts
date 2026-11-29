import { useLayoutEffect, useMemo, useRef, type RefObject } from 'react';
import type { AgentResourceState } from '../controllerTypes';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import { useControlStatus } from './controlStatus';
import { backgrounded, StopObservation } from './stopObservation';

export function useStopObservation(
  session: AgentV2Session | undefined,
  binding: ConversationState['responseBinding'],
  state: RefObject<AgentResourceState>,
  onIdentityChange: (error: unknown) => boolean,
  reload: () => void,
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
  const visibleSession = useRef<AgentV2Session | undefined>(undefined);
  useLayoutEffect(() => {
    visibleSession.current = session;
    return () => {
      visibleSession.current = undefined;
    };
  }, [session]);
  const { notice, stopRequest, presentation, stopOwnsNotice } = useControlStatus(
    session,
    binding,
    onIdentityChange,
    stop,
  );
  const stopPresentation = presentation && {
    phase: presentation.phase,
    delivered: presentation.delivered,
    onCheckStatus: () => {
      const current = state.current;
      if (
        current.status === 'ready' &&
        current.v2 === visibleSession.current &&
        !backgrounded() &&
        stop.isCurrent(presentation.receipt)
      )
        reload();
    },
  };
  return {
    controlStatus: {
      controlNotice: stopOwnsNotice ? undefined : notice,
      stopRequest,
      stopPresentation,
    },
    stop,
  };
}
