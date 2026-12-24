import { requireInputAvailability, type AgentActionOptions } from './actionOptions';
import { savedStop, type StopEnd } from './live';
import { serverRetryAt } from './transport/controls';
import {
  pendingRecoveryKind,
  pendingStopTarget,
  recoverPendingV2Action,
} from './transport/recoverPending';
import { stopUnconfirmedNotice } from './transport/stopOutcome';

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
  | 'live'
> & {
  readonly resetInitialSend: () => void;
  readonly canSpend: () => boolean;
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
  verifyInput,
  setPending,
  setActionError,
  setRequestRevision,
  resetInitialSend,
  canSpend,
  reportFailure,
  live,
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
  const release = () => {
    if (actionAbortRef.current !== controller) return false;
    actionAbortRef.current = undefined;
    actionKindRef.current = undefined;
    setPending(undefined);
    return true;
  };
  actionAbortRef.current = controller;
  actionKindRef.current = 'send';
  resetInitialSend();
  setPending('send');
  setActionError(undefined);
  let endStop: ((end: StopEnd) => void) | undefined;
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
    const kind = pendingRecoveryKind(v2);
    actionKindRef.current = kind;
    const target = pendingStopTarget(v2);
    const end =
      target &&
      live.requestStop(
        { type: 'continued', target, action: 'retry' },
        kind === 'interrupt'
          ? () => {
              controller.abort();
              release();
            }
          : undefined,
      );
    endStop = (known) => end?.({ saved: savedStop(v2.journal.saved, target), ...known });
    const { control, input } = await recoverPendingV2Action(v2, controller.signal, canSpend);
    const retryAt = control.kind === 'waiting' ? control.retryAt : undefined;
    endStop({ retryAt });
    if (input === false)
      setActionError(
        'The original message is still awaiting confirmation. Check the pending request again.',
      );
    else if (
      (control.kind === 'waiting' || control.kind === 'unconfirmed') &&
      live.snapshot().stop.phase !== 'needs_recovery'
    )
      setActionError(stopUnconfirmedNotice(retryAt));
  } catch (error) {
    endStop?.({ retryAt: serverRetryAt(error) });
    reportFailure(error, controller.signal);
  } finally {
    if (release()) setRequestRevision((value) => value + 1);
  }
}
