import { requireInputAvailability, type AgentActionOptions } from './actionOptions';
import { pendingRecoveryKind, recoverPendingV2Action } from './transport/recoverPending';
import { stopOutcomeNotice, type StopAction } from './transport/stopOutcome';

type RecoveryOptions = Pick<
  AgentActionOptions,
  | 'agentId'
  | 'client'
  | 'v2'
  | 'options'
  | 'stateRef'
  | 'actionAbortRef'
  | 'actionKindRef'
  | 'historyIncomplete'
  | 'inputAvailability'
  | 'verifyInput'
  | 'setPending'
  | 'setActionError'
  | 'setRequestRevision'
> & {
  readonly resetInitialSend: () => void;
  readonly canSpend: () => boolean;
  readonly reportFailure: (error: unknown, signal: AbortSignal) => void;
  /** The step a Stop panel offered. Its own text explains the outcome. */
  readonly stopAction?: StopAction;
};

export async function recoverPendingAgentAction({
  agentId,
  client,
  v2,
  options,
  stateRef,
  actionAbortRef,
  actionKindRef,
  historyIncomplete,
  inputAvailability,
  verifyInput,
  setPending,
  setActionError,
  setRequestRevision,
  resetInitialSend,
  canSpend,
  reportFailure,
  stopAction,
}: RecoveryOptions) {
  const legacy =
    v2 === undefined ? client.agentTransport?.legacySession(agentId, options.viewerId) : undefined;
  if (
    (v2 === undefined && legacy === undefined) ||
    actionAbortRef.current !== undefined ||
    historyIncomplete
  )
    return;
  const current = stateRef.current;
  if (
    current.status === 'ready' &&
    current.detail.status === 'starting' &&
    !inputAvailability.allowed
  )
    return;
  const controller = new AbortController();
  actionAbortRef.current = controller;
  actionKindRef.current = 'send';
  resetInitialSend();
  setPending('send');
  setActionError(undefined);
  try {
    if (current.status === 'ready' && current.detail.status === 'starting')
      await requireInputAvailability(verifyInput, controller.signal, v2, legacy, 'required');
    if (v2 === undefined) {
      if (
        legacy?.journal.legacySuggestion.read()?.state === 'pending' &&
        !(await legacy.recoverLegacySuggestion(controller.signal))
      ) {
        setActionError('The original suggestion is still awaiting confirmation.');
      }
      return;
    }
    actionKindRef.current = pendingRecoveryKind(v2);
    const { control, input } = await recoverPendingV2Action(
      v2,
      controller.signal,
      canSpend,
      stopAction,
    );
    const notice =
      input === false
        ? 'The original message is still awaiting confirmation. Check the pending request again.'
        : stopAction === undefined
          ? stopOutcomeNotice(control)
          : undefined;
    if (notice !== undefined) setActionError(notice);
  } catch (error) {
    reportFailure(error, controller.signal);
  } finally {
    if (actionAbortRef.current === controller) {
      actionAbortRef.current = undefined;
      actionKindRef.current = undefined;
      setPending(undefined);
      setRequestRevision((value) => value + 1);
    }
  }
}
