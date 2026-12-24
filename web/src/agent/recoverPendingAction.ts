import { requireInputAvailability, startAction, type AgentActionOptions } from './actionOptions';
import { sameResponse, savedStops, type StopEnd, type StopTarget } from './live';
import { serverRetryAt } from './transport/controls';
import {
  pendingRecoveryKind,
  pendingStop,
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
  readonly reportFailure: (error: unknown, signal: AbortSignal, explained?: boolean) => void;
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
  const { controller, release } = startAction(
    { actionAbortRef, actionKindRef, setPending, setActionError },
    'send',
  );
  resetInitialSend();
  let endStop: ((end: StopEnd) => void) | undefined;
  let target: StopTarget | undefined;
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
    const stop = pendingStop(v2);
    target = stop?.target;
    const end =
      stop &&
      live.requestStop(
        { type: 'continued', ...stop, action: 'retry' },
        kind === 'interrupt'
          ? () => {
              controller.abort();
              release();
            }
          : undefined,
      );
    if (stop && !end) return;
    endStop = (known) => end?.({ saved: savedStops(v2.journal.saved, target), ...known });
    const { control, input } = await recoverPendingV2Action(v2, controller.signal, canSpend);
    const retryAt = control.kind === 'waiting' ? control.retryAt : undefined;
    endStop({ retryAt, refused: control.kind === 'refused' ? control.reason : undefined });
    const unanswered = pendingStop(v2);
    if (input === false)
      setActionError(
        'The original message is still awaiting confirmation. Check the pending request again.',
      );
    // The Stop state speaks for the running response only.
    else if (unanswered && !sameResponse(live.running, unanswered.target))
      setActionError(stopUnconfirmedNotice(retryAt));
  } catch (error) {
    endStop?.({ retryAt: serverRetryAt(error) });
    const { stop } = live.snapshot();
    const explained =
      stop.phase === 'needs_recovery' && !stop.withMessage && sameResponse(live.running, target);
    reportFailure(error, controller.signal, explained);
  } finally {
    if (release()) setRequestRevision((value) => value + 1);
    live.requestEnded();
  }
}
