import { legacyAgentInput } from './legacyAgentInput';
import { useFundingDispatchGuard } from '../data/useFundingDispatchGuard';
import { FundingDispatchDenied } from '../data/fundingDispatchDenied';
import { useCallback, useContext, useLayoutEffect, useRef, useState } from 'react';
import {
  matchesCurrentAnswer,
  requireInputAvailability,
  useAgentActionContext,
  type AgentActionOptions,
} from './actionOptions';
import { SandboxFundingContext } from '../data/sandboxStanding';
import type { ConversationState } from './model';
import { useActionFailureReporter, type InputErrorOwner } from './actionError';
import type { AgentCommand, ApprovalDecision, MessageAcceptance } from './controllerTypes';
import { ApiError, TransportError, type AnswerContext } from '@cma/client';
import { DraftBindingError } from './draftDelivery';
import {
  isLegacySuggestionRefusal,
  isV2InputRefusal,
  MESSAGE_NOT_SENT,
  stoppedInputMessage,
} from './controllerError';
import { pausedSendRefused, trackPausedSend } from './pausedSendObservation';
import { agentRestartReady } from './controlReadiness';
import { inputRateLimited } from './transport/submit';
import { recoverPendingAgentAction } from './recoverPendingAction';
import { runId } from './transport/runId';
import { SteeringNotSubmittedError, submitV2Control } from './transport/controls';
import * as interruption from './transport/interruption';
import type { StopAction, StopRequestOutcome } from './transport/stopOutcome';
export function useAgentActions({
  agentId,
  client,
  historyIncomplete,
  commandsBlocked,
  activeTurn,
  inputAvailability,
  requireInputProof,
  verifyInput,
  actionAbortRef,
  actionKindRef,
  replayAbortRef,
  stateRef,
  keys,
  v2,
  setPending,
  setActionError,
  setReplayRevision,
  setRequestRevision,
  applyLive,
  reload,
  refreshDetail,
  errorMessage,
  onIdentityChange,
  options,
}: AgentActionOptions) {
  const canSpend = useFundingDispatchGuard();
  const reportFundingRefusal = useContext(SandboxFundingContext)?.reportRefusal;
  const [initialSend, setInitialSend] = useState<'send' | ConversationState['responseBinding']>();
  const { context, currentContext, currentCommandsBlocked } = useAgentActionContext(
    agentId,
    client,
    options.viewerId,
    options.authEpoch,
    inputAvailability.allowed,
    commandsBlocked,
  );
  const latestVerifyInput = useRef(verifyInput);
  useLayoutEffect(() => {
    latestVerifyInput.current = verifyInput;
  }, [verifyInput]);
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
  const run = useCallback(
    async (
      approval: { readonly id: string; readonly decision: ApprovalDecision } | string,
      onAccepted?: (receipt?: MessageAcceptance) => void,
      onReceiptObserved?: (receipt: MessageAcceptance) => void,
      onRefused?: (reason?: 'answer_changed' | 'suggestions_unavailable') => void,
      mode: 'send' | 'steer' | 'interrupt' = 'send',
      ordinaryInput?: { notify?: () => void; confirm?: () => number },
      answerContext?: AnswerContext,
    ) => {
      if (
        currentContext.current !== context ||
        agentId === undefined ||
        actionAbortRef.current !== undefined ||
        ((commandsBlocked || currentCommandsBlocked.current) && typeof approval !== 'string') ||
        !inputAvailability.allowed
      ) {
        if (typeof approval === 'string' && mode === 'send') onRefused?.();
        return;
      }
      const current = stateRef.current;
      if (current.status !== 'ready' || current.detail.id !== agentId) {
        if (typeof approval === 'string' && mode === 'send') onRefused?.();
        return;
      }
      if (
        historyIncomplete &&
        typeof approval !== 'string' &&
        !current.conversation.approvals.some((request) => request.id === approval.id)
      )
        return;
      if (answerContext && !matchesCurrentAnswer(current.conversation, answerContext)) {
        onRefused?.('answer_changed');
        setActionError('This answer has changed. Use the latest answer or write a new message.');
        return;
      }
      let session = current.v2;
      let actionContext = context;
      const ordinarySend = typeof approval === 'string' && mode === 'send';
      const sandboxId = current.detail.sandbox.id;
      const workspaceId = current.detail.workspace.id;
      const sameTarget = (
        target: typeof stateRef.current,
      ): target is Extract<typeof stateRef.current, { status: 'ready' }> =>
        target.status === 'ready' &&
        target.detail.id === agentId &&
        target.detail.sandbox.id === sandboxId &&
        target.detail.workspace.id === workspaceId;
      const ownsDispatch = () => {
        const target = stateRef.current;
        return (
          currentContext.current === actionContext &&
          (!ordinarySend ||
            (actionAbortRef.current === controller &&
              !controller.signal.aborted &&
              sameTarget(target) &&
              target.v2 === session))
        );
      };
      const requireFunding = () => {
        if (!ownsDispatch() || !canSpend()) throw new FundingDispatchDenied();
      };
      const legacy =
        session === undefined
          ? client.agentTransport?.legacySession(agentId, options.viewerId)
          : undefined;
      if (
        current.detail.status === 'starting' &&
        (session === undefined || typeof approval !== 'string')
      ) {
        if (typeof approval === 'string' && mode === 'send') onRefused?.();
        return;
      }
      if (session === undefined) replayAbortRef.current?.abort();
      const controller = new AbortController();
      actionAbortRef.current = controller;
      const approving = typeof approval !== 'string';
      actionKindRef.current = approving ? 'approval' : 'send';
      setInitialSend(
        approving || mode === 'steer'
          ? undefined
          : mode === 'send'
            ? 'send'
            : current.conversation.responseBinding,
      );
      setPending(approving ? 'approval' : 'send');
      setActionError(undefined);
      let accepted = false;
      let recoveringInput = false;
      const acceptControl = (receipt: MessageAcceptance) => {
        if (controller.signal.aborted || currentContext.current !== context) return;
        accepted = true;
        onReceiptObserved?.(receipt);
        onAccepted?.(receipt);
      };
      let submittedMode = mode;
      let legacyKey: string | undefined;
      let retainedInput: InputErrorOwner | undefined;
      let checked = false;
      let paused: ReturnType<typeof trackPausedSend> | undefined;
      const ownsReceipt = () =>
        !controller.signal.aborted &&
        (currentContext.current === actionContext ||
          (paused?.dispatched() && currentContext.current?.scope === context.scope));
      const refuseSend = (error?: unknown) => {
        if (
          actionAbortRef.current === controller &&
          currentContext.current?.scope === context.scope
        )
          setActionError(
            error !== undefined && sameTarget(stateRef.current)
              ? errorMessage(error)
              : MESSAGE_NOT_SENT,
          );
        onRefused?.();
      };
      try {
        const policy = requireInputProof ? 'required' : 'new-input';
        let onPausedDispatch = await requireInputAvailability(
          verifyInput,
          controller.signal,
          session,
          legacy,
          policy,
        );
        if (!ownsDispatch()) {
          if (!ordinarySend) return;
          const nextContext = currentContext.current;
          const target = stateRef.current;
          if (
            actionAbortRef.current !== controller ||
            controller.signal.aborted ||
            nextContext?.scope !== context.scope ||
            !nextContext.allowed ||
            !sameTarget(target) ||
            target.v2?.owner !== session?.owner ||
            (target.detail.status === 'starting' && target.v2 === undefined) ||
            answerContext !== undefined ||
            latestVerifyInput.current === undefined
          ) {
            refuseSend();
            return;
          }
          actionContext = nextContext;
          session = target.v2;
          onPausedDispatch = await requireInputAvailability(
            latestVerifyInput.current,
            controller.signal,
            session,
            legacy,
            'required',
          );
          if (!ownsDispatch()) {
            refuseSend();
            return;
          }
        }
        const observation = trackPausedSend(onPausedDispatch);
        paused = observation;
        checked = true;
        if (session !== undefined) {
          const dispatchSession = session;
          const sendInput = async (text: string, fallbackTurn?: () => number) => {
            submittedMode = 'send';
            recoveringInput = dispatchSession.journal.read()?.state === 'pending';
            setInitialSend(recoveringInput ? undefined : 'send');
            const result = await dispatchSession.send(
              text,
              (receipt) => {
                if (!ownsReceipt()) return;
                accepted = true;
                onAccepted?.(receipt);
              },
              controller.signal,
              (receipt) => {
                observation.identify(receipt);
                if (ownsReceipt()) onReceiptObserved?.(receipt);
              },
              answerContext,
              (key) => {
                retainedInput = { session: dispatchSession, key };
              },
              () => {
                if (ordinarySend && !ownsDispatch()) throw new FundingDispatchDenied();
                if (!recoveringInput) requireFunding();
                return fallbackTurn?.();
              },
              observation.dispatch,
            );
            if (result === 'refused') observation.settle();
            if (result === 'refused' && ownsReceipt()) {
              onRefused?.();
              setActionError(inputRateLimited(dispatchSession.journal));
            }
          };
          if (approving) {
            const scope = `agent:${agentId}:approval:${approval.id}:${approval.decision}`;
            await submitV2Control(
              session,
              current.conversation.responseBinding,
              { type: 'resolve_approval', approval_id: approval.id, decision: approval.decision },
              runId(),
              controller.signal,
            );
            keys.settle(scope);
          } else if (mode === 'interrupt') {
            const result = await interruption.submitV2Interruption(
              session,
              current.conversation.responseBinding,
              approval,
              runId(),
              controller.signal,
              requireFunding,
            );
            if (result === undefined) {
              if (controller.signal.aborted || currentContext.current !== context) return;
              await sendInput(approval, () =>
                interruption.confirmOrdinaryInput(current, stateRef.current, ordinaryInput?.notify),
              );
              return;
            }
            acceptControl({
              commandId: result.response.receipt.command_id,
              responseId: result.response.receipt.response_id!,
            });
          } else if (mode === 'steer' && current.conversation.responseBinding !== undefined) {
            const result = await submitV2Control(
              session,
              current.conversation.responseBinding,
              { type: 'steer', text: approval },
              runId(),
              controller.signal,
              requireFunding,
            );
            if (result === undefined) return;
            acceptControl({
              commandId: result.control.receipt.command_id,
              responseId: result.target.response_id,
            });
          } else await sendInput(approval, ordinaryInput?.confirm);
          return;
        }
        if (answerContext !== undefined && !approving) {
          if (!legacy)
            throw new Error('Suggestion recovery is unavailable. Use the message composer.');
          await legacy.authorize(controller.signal);
          const previous = legacy.journal.legacySuggestion.read();
          if (previous?.state !== 'pending') requireFunding();
          const retained = legacy.journal.legacySuggestion.retain(approval, answerContext);
          if (previous?.state === 'pending') {
            setInitialSend(undefined);
            const runId = await legacy.recoverLegacySuggestion(controller.signal);
            if (!runId) throw new Error('The original suggestion is still awaiting confirmation.');
            if (!controller.signal.aborted && currentContext.current === context)
              onAccepted?.({ runId });
            return;
          }
          legacyKey = retained.key;
        } else if (legacy?.journal.legacySuggestion.read()?.state === 'pending') {
          throw new Error('Recover your pending suggestion before sending another message.');
        }
        controller.signal.throwIfAborted();
        if (!approving && legacyKey === undefined) requireFunding();
        if (!approving && mode === 'send') observation.dispatch();
        await client.runAgent(
          legacyAgentInput(agentId, legacyKey ?? runId(), approval, answerContext),
          {
            signal: controller.signal,
            ...(legacyKey ? { idempotencyKey: legacyKey } : {}),
            onEvent: (event) => {
              const apply = () => {
                if (controller.signal.aborted || event.threadId !== agentId) return;
                if (!accepted && event.type !== 'RUN_ERROR') {
                  if (legacyKey) legacy?.journal.legacySuggestion.accepted(legacyKey, event.runId);
                  accepted = true;
                  onAccepted?.({ runId: event.runId });
                }
                if (event.type === 'RUN_FINISHED' || event.type === 'RUN_ERROR')
                  observation.settle();
                applyLive(event);
              };
              if (legacyKey) return legacy?.authorize(controller.signal).then(apply);
              apply();
            },
          },
        );
      } catch (error: unknown) {
        // Once AG-UI accepted the run, the read-only replay resumed below owns
        // its outcome. Losing the POST stream is no reason to resend a message.
        if (session === undefined && accepted && error instanceof TransportError) return;
        if (ordinarySend && !checked && !ownsDispatch()) {
          refuseSend(error);
          return;
        }
        if (pausedSendRefused(error)) paused?.settle();
        if (error instanceof FundingDispatchDenied) {
          if (ordinarySend && !ownsDispatch()) refuseSend();
          else if (currentContext.current === actionContext && !controller.signal.aborted)
            onRefused?.();
          return;
        }
        if (!controller.signal.aborted && !accepted && currentContext.current === actionContext)
          reportFundingRefusal?.(error);
        if (
          ownsReceipt() &&
          session !== undefined &&
          answerContext &&
          !accepted &&
          !recoveringInput &&
          error instanceof ApiError &&
          error.status === 422 &&
          error.code === 'responses_field_unsupported'
        ) {
          onRefused?.('suggestions_unavailable');
          setActionError(
            'Suggested replies are unavailable on this server. Continue in the message composer.',
          );
          return;
        }
        if (ownsReceipt() && legacyKey && !accepted && isLegacySuggestionRefusal(error)) {
          legacy?.journal.legacySuggestion.refused(legacyKey);
          onRefused?.(error.status === 409 ? 'answer_changed' : undefined);
        }
        if (
          ownsReceipt() &&
          session !== undefined &&
          !approving &&
          !accepted &&
          !recoveringInput &&
          (!checked ||
            error instanceof DraftBindingError ||
            error instanceof interruption.InterruptionNotSubmittedError ||
            error instanceof SteeringNotSubmittedError ||
            isV2InputRefusal(error, submittedMode))
        )
          onRefused?.(
            answerContext &&
              error instanceof ApiError &&
              error.code === 'agent_command_not_admissible'
              ? 'answer_changed'
              : undefined,
          );
        if (ordinarySend && !checked && session === undefined) onRefused?.();
        if (!controller.signal.aborted && !onIdentityChange(error))
          setActionError(
            (!approving && !accepted && stoppedInputMessage(error, stateRef.current, agentId)) ||
              errorMessage(error),
            retainedInput,
          );
      } finally {
        if (actionAbortRef.current === controller) {
          actionAbortRef.current = undefined;
          actionKindRef.current = undefined;
          setInitialSend(undefined);
          setPending(undefined);
          setRequestRevision((value) => value + 1);
          if (session === undefined) setReplayRevision((value) => value + 1);
        }
      }
    },
    [
      canSpend,
      agentId,
      applyLive,
      client,
      context,
      currentCommandsBlocked,
      currentContext,
      historyIncomplete,
      commandsBlocked,
      inputAvailability.allowed,
      requireInputProof,
      verifyInput,
      keys,
      stateRef,
      actionAbortRef,
      actionKindRef,
      errorMessage,
      onIdentityChange,
      reportFundingRefusal,
      options.viewerId,
      replayAbortRef,
      setActionError,
      setPending,
      setReplayRevision,
      setRequestRevision,
    ],
  );
  const command = useCallback(
    async (
      name: Exclude<AgentCommand, 'send' | 'approval'>,
      operation: (id: string, key: string, signal: AbortSignal) => Promise<void>,
      requireStop = false,
    ): Promise<StopRequestOutcome | undefined> => {
      const mayPreemptSend = name === 'interrupt' && actionKindRef.current === 'send';
      const ready =
        name === 'restart'
          ? agentRestartReady(stateRef.current, agentId)
          : !commandsBlocked && !currentCommandsBlocked.current;
      if (currentContext.current !== context || !ready) {
        if (requireStop)
          throw new Error('Agent activity is still loading. Try again when it is available.');
        return;
      }
      if (name === 'interrupt' && !activeTurn) return { kind: 'over' };
      if (agentId === undefined || (actionAbortRef.current !== undefined && !mayPreemptSend)) {
        if (requireStop) throw new Error('Another Agent action is still being confirmed.');
        return;
      }
      if (name === 'interrupt') actionAbortRef.current?.abort();
      const scope = `agent:${agentId}:${name}`;
      const controller = new AbortController();
      actionAbortRef.current = controller;
      actionKindRef.current = name;
      setPending(name);
      setActionError(undefined);
      let outcome: StopRequestOutcome = { kind: 'accepted' };
      try {
        const current = stateRef.current;
        const turnControl =
          name === 'interrupt' && current.status === 'ready' && current.v2 !== undefined;
        if (turnControl) {
          setInitialSend(current.conversation.responseBinding);
          outcome = await submitV2Control(
            current.v2,
            current.conversation.responseBinding,
            { type: 'cancel' },
            runId(),
            controller.signal,
          );
        } else {
          const session = current.status === 'ready' ? current.v2 : undefined;
          await session?.authorize(controller.signal);
          if (name === 'restart' && !canSpend()) return;
          await operation(agentId, keys.for(scope), controller.signal);
          await session?.authorize(controller.signal);
        }
        keys.settle(scope);
        if (!turnControl) options.onHierarchyChange?.();
        if (name === 'delete') options.onDeleted?.();
        else if (name === 'stop' && v2 !== undefined) refreshDetail();
        else if (name !== 'interrupt' || (v2 === undefined && !requireStop)) reload();
        return outcome;
      } catch (error: unknown) {
        reportFailure(error, controller.signal);
        if (requireStop) throw error;
      } finally {
        if (actionAbortRef.current === controller) {
          actionAbortRef.current = undefined;
          actionKindRef.current = undefined;
          setInitialSend(undefined);
          setPending(undefined);
          setRequestRevision((value) => value + 1);
          if (name === 'interrupt' && v2 === undefined) setReplayRevision((value) => value + 1);
        }
      }
    },
    [
      canSpend,
      activeTurn,
      context,
      currentCommandsBlocked,
      currentContext,
      agentId,
      commandsBlocked,
      keys,
      options,
      reload,
      refreshDetail,
      stateRef,
      v2,
      actionAbortRef,
      actionKindRef,
      reportFailure,
      setActionError,
      setPending,
      setReplayRevision,
      setRequestRevision,
    ],
  );
  const recoverPending = async (stopAction?: StopAction) => {
    if (currentContext.current !== context) return;
    return recoverPendingAgentAction({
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
      resetInitialSend: () => setInitialSend(undefined),
      canSpend: () => ownsAction() && canSpend(),
      reportFailure,
      stopAction,
    });
  };
  return { run, command, recoverPending, initialSend };
}
