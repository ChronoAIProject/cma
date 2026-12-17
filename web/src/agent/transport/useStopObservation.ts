import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type RefObject,
} from 'react';
import type { AgentCommand, AgentResourceState } from '../controllerTypes';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import { useControlStatus } from './controlStatus';
import { backgrounded, StopObservation } from './stopObservation';
import type { StopRetryPhase } from './stopRetryObservation';
import { checkRestoredStop } from './controls';

const noObservation = () => undefined;
const noSubscription = () => () => {};

export function useStopObservation(
  session: AgentV2Session | undefined,
  binding: ConversationState['responseBinding'],
  state: RefObject<AgentResourceState>,
  onIdentityChange: (error: unknown) => boolean,
  reload: () => void,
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
  const visibleSession = useRef<AgentV2Session | undefined>(undefined);
  useLayoutEffect(() => {
    visibleSession.current = session;
    return () => {
      visibleSession.current = undefined;
    };
  }, [session]);
  const { notice, stopRequest, presentation, stopOwnsNotice, pendingStopKey, pendingStopReadOnly } =
    useControlStatus(session, binding, onIdentityChange, stop);
  const retry = useSyncExternalStore(
    session?.stopRetry.subscribe ?? noSubscription,
    session?.stopRetry.read ?? noObservation,
  );
  // Only a Stop retained before this view opened needs a receipt check.
  const restored = useMemo(() => {
    try {
      const control = session?.journal.readControl();
      if (control?.commandId === null && control.body.command.type === 'cancel') return control;
    } catch {
      // The session may already belong to a revoked identity.
    }
  }, [session]);
  const [checked, setChecked] = useState<typeof restored>();
  const checkingStopReceipt =
    restored !== undefined &&
    restored !== checked &&
    pending === undefined &&
    retry?.key !== restored.key;
  useEffect(() => {
    if (!checkingStopReceipt || !session || !restored) return;
    const controller = new AbortController();
    void checkRestoredStop(session, restored, controller.signal)
      .catch((error: unknown) => {
        if (!controller.signal.aborted) onIdentityChange(error);
      })
      .finally(() => {
        if (!controller.signal.aborted) setChecked(restored);
      });
    return () => controller.abort();
  }, [checkingStopReceipt, session, restored, onIdentityChange]);
  let stopRetry: StopRetryPhase | undefined;
  if (pendingStopKey !== undefined && !checkingStopReceipt) {
    const stage = retry?.key === pendingStopKey ? retry.stage : undefined;
    stopRetry =
      stage ??
      (pending === undefined ? { phase: 'needs-recovery', automaticRetryEnded: false } : undefined);
    if (stopRetry?.phase === 'needs-recovery' && pendingStopReadOnly)
      stopRetry = { ...stopRetry, statusOnly: true };
  }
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
      stopRetry,
      checkingStopReceipt,
    },
    stop,
  };
}
