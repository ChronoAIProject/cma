import type { AgentActionOptions } from './actionOptions';
import { recoverPendingV2Action } from './transport/recoverPending';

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
  | 'setPending'
  | 'setActionError'
  | 'setRequestRevision'
> & {
  readonly resetInitialSend: () => void;
  readonly canRetryAborted: () => boolean;
  readonly reportFailure: (error: unknown, signal: AbortSignal) => void;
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
  setPending,
  setActionError,
  setRequestRevision,
  resetInitialSend,
  canRetryAborted,
  reportFailure,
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
    if (v2 === undefined) {
      if (
        legacy?.journal.legacySuggestion.read()?.state === 'pending' &&
        !(await legacy.recoverLegacySuggestion(controller.signal))
      ) {
        setActionError('The original suggestion is still awaiting confirmation.');
      }
      return;
    }
    const control = v2.journal.readControl();
    if (
      control?.commandId === null &&
      control.body.command.type === 'cancel' &&
      v2.journal.read()?.state !== 'pending'
    )
      actionKindRef.current = 'interrupt';
    if ((await recoverPendingV2Action(v2, controller.signal, canRetryAborted)) === false) {
      setActionError(
        'The original message is still awaiting confirmation. Check the pending request again.',
      );
    }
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
