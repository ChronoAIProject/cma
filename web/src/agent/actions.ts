import { useCallback, useContext } from 'react';
import { TransportError } from '@cma/client';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { useFundingDispatchGuard } from '../data/useFundingDispatchGuard';
import {
  requireInputAvailability,
  startAction,
  useAgentActionContext,
  type AgentActionOptions,
} from './actionOptions';
import { useActionFailureReporter } from './actionError';
import { agentRestartReady } from './controlReadiness';
import type { ApprovalDecision } from './controllerTypes';
import { recoverPendingAgentAction } from './recoverPendingAction';
import { submitV2Control } from './transport/controls';
import { runId } from './transport/runId';
import { useStopCommands } from './useStopCommands';

/** What a person can do besides writing: answer an approval, stop the response, restart. */
export function useAgentActions({
  agentId,
  client,
  historyIncomplete,
  commandsBlocked,
  activeTurn,
  inputAvailability,
  verifyInput,
  actionAbortRef,
  stateRef,
  keys,
  v2,
  setPending,
  setActionError,
  setRequestRevision,
  reload,
  errorMessage,
  onIdentityChange,
  options,
  live,
  displayed,
}: AgentActionOptions) {
  const canSpend = useFundingDispatchGuard();
  const reportFundingRefusal = useContext(SandboxFundingContext)?.reportRefusal;
  const { context, currentContext, currentCommandsBlocked } = useAgentActionContext(
    agentId,
    client,
    options.viewerId,
    options.authEpoch,
    inputAvailability.allowed,
    commandsBlocked,
  );
  const ownsAction = useCallback(
    () => currentContext.current === context,
    [context, currentContext],
  );
  const reportFailure = useActionFailureReporter({
    onIdentityChange,
    errorMessage,
    setActionError,
    ownsAction,
    reportFundingRefusal,
  });
  const approve = async (id: string, decision: ApprovalDecision) => {
    if (
      !ownsAction() ||
      agentId === undefined ||
      actionAbortRef.current !== undefined ||
      commandsBlocked ||
      currentCommandsBlocked.current ||
      !inputAvailability.allowed
    )
      return;
    const current = stateRef.current;
    if (
      current.status !== 'ready' ||
      current.detail.id !== agentId ||
      current.detail.status === 'starting'
    )
      return;
    const { conversation, v2: session } = current;
    if (historyIncomplete && !conversation.approvals.some((request) => request.id === id)) return;
    const { controller, release } = startAction(
      { actionAbortRef, setPending, setActionError },
      'approval',
    );
    const { signal } = controller;
    // In the older protocol the answer to the approval carries the events that follow.
    const answer = session === undefined ? live.answer() : undefined;
    let accepted = false;
    try {
      await requireInputAvailability(verifyInput, signal);
      if (!ownsAction()) return;
      if (session) {
        const command = { type: 'resolve_approval', approval_id: id, decision } as const;
        await submitV2Control(session, conversation.responseBinding, command, runId(), signal);
        return;
      }
      await client.runAgent(
        {
          threadId: agentId,
          runId: runId(),
          resume: [{ interruptId: id, status: 'resolved', payload: { decision } }],
        },
        {
          signal,
          onEvent: (event) => {
            if (signal.aborted || event.threadId !== agentId) return;
            if (event.type !== 'RUN_ERROR') accepted = true;
            answer?.read(event);
          },
        },
      );
    } catch (error: unknown) {
      // The server has it, and the stream shows what follows.
      if (!(accepted && error instanceof TransportError)) reportFailure(error, signal);
    } finally {
      answer?.end();
      if (release()) setRequestRevision((value) => value + 1);
      live.requestEnded();
    }
  };
  const restart = async () => {
    const restartAgent = client.restartAgent?.bind(client);
    if (
      restartAgent === undefined ||
      agentId === undefined ||
      currentContext.current !== context ||
      !agentRestartReady(stateRef.current, agentId) ||
      actionAbortRef.current !== undefined
    )
      return;
    const scope = `agent:${agentId}:restart`;
    const { controller, release } = startAction(
      { actionAbortRef, setPending, setActionError },
      'restart',
    );
    const { signal } = controller;
    try {
      const current = stateRef.current;
      const session = current.status === 'ready' ? current.v2 : undefined;
      await session?.authorize(signal);
      if (!canSpend()) return;
      await restartAgent(agentId, { idempotencyKey: keys.for(scope), signal });
      await session?.authorize(signal);
      keys.settle(scope);
      options.onHierarchyChange?.();
      live.restarted();
    } catch (error: unknown) {
      reportFailure(error, signal);
    } finally {
      if (release()) setRequestRevision((value) => value + 1);
    }
  };
  const stop = useStopCommands({
    agentId,
    client,
    activeTurn,
    actionAbortRef,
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
  });
  const recoverPending = async () => {
    if (!ownsAction()) return;
    return recoverPendingAgentAction({
      v2,
      actionAbortRef,
      historyIncomplete,
      setPending,
      setActionError,
      setRequestRevision,
      reportFailure,
      live,
    });
  };
  return { approve, restart: client.restartAgent && restart, stop, recoverPending };
}
