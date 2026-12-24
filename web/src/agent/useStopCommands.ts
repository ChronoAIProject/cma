import { startAction, type AgentActionOptions } from './actionOptions';
import type { AgentResourceState } from './controllerTypes';
import { sameResponse, savedStops, stopView, type StopAction, type StopContinuation } from './live';
import { runId } from './transport/runId';
import { continueV2Stop, serverRetryAt, submitV2Control } from './transport/controls';

/** `over`: the response had already ended. Anything else shows in the Stop state. */
export type StopRequestResult = 'requested' | 'over';

interface StopCommandOptions extends Pick<
  AgentActionOptions,
  | 'agentId'
  | 'client'
  | 'activeTurn'
  | 'actionAbortRef'
  | 'actionKindRef'
  | 'stateRef'
  | 'keys'
  | 'setPending'
  | 'setActionError'
  | 'setRequestRevision'
  | 'reload'
  | 'options'
  | 'live'
  | 'displayed'
> {
  /** `explained`: the Stop state already says what happened. */
  readonly reportFailure: (error: unknown, signal: AbortSignal, explained: boolean) => void;
}

export function sameStopResponse(
  displayed: AgentResourceState,
  current: AgentResourceState,
): boolean {
  if (
    displayed.status !== 'ready' ||
    current.status !== 'ready' ||
    displayed.v2 !== current.v2 ||
    displayed.detail.id !== current.detail.id ||
    displayed.conversation.activeRunId !== current.conversation.activeRunId
  )
    return false;
  const shown = displayed.conversation.responseBinding;
  const live = current.conversation.responseBinding;
  return (
    shown?.responseId === live?.responseId &&
    shown?.commandId === live?.commandId &&
    shown?.turnSequence === live?.turnSequence &&
    (shown === undefined || current.conversation.activeRunId === String(shown.turnSequence))
  );
}

/** Everything a person can ask about Stop. What happened is reported to `live`. */
export function useStopCommands({
  agentId,
  client,
  activeTurn,
  actionAbortRef,
  actionKindRef,
  stateRef,
  keys,
  setPending,
  setActionError,
  setRequestRevision,
  reload,
  options,
  live,
  displayed,
  reportFailure,
}: StopCommandOptions) {
  /** Stop may replace a message that is still being sent, but no other action. */
  const refusal = () => {
    if (!sameStopResponse(displayed, stateRef.current)) return 'This response is no longer active.';
    const { stop } = live.snapshot();
    if (stop.phase === 'unavailable') return stopView(stop).text;
    if (actionAbortRef.current !== undefined && actionKindRef.current !== 'send')
      return 'Another Agent action is still being confirmed.';
  };

  const request = async (
    action: 'press' | StopContinuation,
    takeover = false,
  ): Promise<StopRequestResult> => {
    const before = live.snapshot().stop;
    // The desktop wants the response to end, and the server says that it has.
    if (before.phase === 'unavailable' && before.reason === 'inactive') return 'over';
    const refused = refusal();
    if (refused !== undefined) throw new Error(refused);
    const current = stateRef.current;
    const target = live.running;
    if (!activeTurn || agentId === undefined || !target || current.status !== 'ready')
      return 'over';
    const session = current.v2;
    const end = live.requestStop(
      action === 'press'
        ? { type: 'pressed', target, takeover }
        : { type: 'continued', target, action },
      () => {
        controller.abort();
        release();
      },
    );
    // A Stop is on its way already, or the conversation counts down until the next one. The
    // desktop waits for the same end of the response.
    if (!end) return 'requested';
    actionAbortRef.current?.abort();
    const { controller, release } = startAction(
      { actionAbortRef, actionKindRef, setPending, setActionError },
      'interrupt',
    );
    const { signal } = controller;
    try {
      if (session) {
        const saved = session.journal.readControl();
        // A wait can end before anything was saved for this response. Then "Try stopping again" is
        // a first request, also if a Stop of an earlier response still has no answer.
        const repeats =
          saved?.commandId === null &&
          saved.body.command.type === 'cancel' &&
          saved.responseId === target.responseId;
        const outcome =
          action === 'check' || (action === 'retry' && repeats)
            ? await continueV2Stop(session, signal, action)
            : await submitV2Control(
                session,
                current.conversation.responseBinding,
                { type: 'cancel' },
                runId(),
                signal,
              );
        end({
          saved: savedStops(session.journal.saved, target),
          retryAt: outcome.kind === 'waiting' ? outcome.retryAt : undefined,
          refused: outcome.kind === 'refused' ? outcome.reason : undefined,
        });
        if (outcome.kind === 'refused' && outcome.reason === 'inactive') return 'over';
        const { stop } = live.snapshot();
        // The button gives the reason. The desktop has to show it itself.
        if (takeover && outcome.kind === 'refused' && stop.phase === 'unavailable')
          throw new Error(stopView(stop).text);
        return outcome.kind === 'over' ? 'over' : 'requested';
      }
      // The key names the response. The server would answer an older one without a new Stop.
      const scope = `agent:${agentId}:interrupt:${target.turn}`;
      await client.interruptAgent(agentId, { idempotencyKey: keys.for(scope), signal });
      keys.settle(scope);
      end({ saved: [{ state: 'accepted' }] });
      options.onHierarchyChange?.();
      if (!takeover) reload();
      return 'requested';
    } catch (error: unknown) {
      // The response ended while its Stop was on the way. That is what was asked for.
      if (signal.aborted && !sameResponse(live.running, target)) return 'over';
      end({
        saved: savedStops(session?.journal.saved, target),
        retryAt: serverRetryAt(error),
      });
      const explained = live.snapshot().stop.phase === 'needs_recovery';
      reportFailure(error, signal, explained);
      if (takeover && !explained) throw error;
      return 'requested';
    } finally {
      if (release()) setRequestRevision((value) => value + 1);
    }
  };

  /** A button cannot offer a step that `refusal` names, so there is nothing to add here. */
  const unlessRefused = async (action: 'press' | StopContinuation) => {
    if (refusal() === undefined) await request(action);
  };

  return {
    interrupt: () => unlessRefused('press'),
    /** The caller waits for the response to end, so a request that cannot start is an error. */
    interruptForControl: () => request('press', true),
    continueStop: async (action: StopAction) => {
      if (action !== 'reload') return unlessRefused(action);
      if (!document.hidden && sameStopResponse(displayed, stateRef.current)) reload();
    },
  };
}
