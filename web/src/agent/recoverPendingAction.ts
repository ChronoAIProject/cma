import { startAction, type AgentActionOptions } from './actionOptions';
import { sameResponse, unansweredStop, type StopEnd } from './live';
import { recoverV2Control, serverRetryAt } from './transport/controls';
import { stopUnconfirmedNotice } from './transport/stopOutcome';

type RecoveryOptions = Pick<
  AgentActionOptions,
  | 'v2'
  | 'actionAbortRef'
  | 'historyIncomplete'
  | 'setPending'
  | 'setActionError'
  | 'setRequestRevision'
  | 'live'
> & {
  readonly reportFailure: (error: unknown, signal: AbortSignal, explained?: boolean) => void;
};

/** The person wants to know what became of an approval or a Stop without an answer. */
export async function recoverPendingAgentAction({
  v2,
  actionAbortRef,
  historyIncomplete,
  setPending,
  setActionError,
  setRequestRevision,
  reportFailure,
  live,
}: RecoveryOptions) {
  if (v2 === undefined || actionAbortRef.current !== undefined || historyIncomplete) return;
  const { saved } = v2.journal;
  const stop = unansweredStop(saved);
  const target = stop && { turn: String(stop.body.turn_sequence), responseId: stop.responseId };
  const { controller, release } = startAction(
    { actionAbortRef, setPending, setActionError },
    stop ? 'interrupt' : 'approval',
  );
  let endStop: ((end: StopEnd) => void) | undefined;
  try {
    if (target) {
      const end = live.requestStop({ type: 'continued', target, action: 'retry' }, () => {
        controller.abort();
        release();
      });
      if (!end) return;
      endStop = (known) => end({ saved: live.savedStops(target, v2), ...known });
    }
    const outcome = await recoverV2Control(v2, controller.signal);
    const retryAt = outcome.kind === 'waiting' ? outcome.retryAt : undefined;
    endStop?.({ retryAt, refused: outcome.kind === 'refused' ? outcome.reason : undefined });
    // The Stop state speaks for the running response only.
    if (unansweredStop(saved) && !sameResponse(live.running, target))
      setActionError(stopUnconfirmedNotice(retryAt));
  } catch (error) {
    endStop?.({ retryAt: serverRetryAt(error) });
    const { stop: shown } = live.snapshot();
    const explained = shown.phase === 'needs_recovery' && sameResponse(live.running, target);
    reportFailure(error, controller.signal, explained);
  } finally {
    if (release()) setRequestRevision((value) => value + 1);
    live.requestEnded();
  }
}
