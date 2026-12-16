import { useAgentDetailRefresh } from './detailRefresh';
import { useOpenAgent } from './historyPublication';
import * as controlReadiness from './controlReadiness';
import { useAgentTitle } from './useAgentTitle';
import { usePreparationProgress } from './preparationProgress';
import { queueObservationRevision } from './queueObservationRevision';
import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from 'react';
import { useControllerMode } from './controllerMode';
import { agentReadRetryAt, errorMessage, isAgentAccessIssue } from './controllerError';
export { loadAgent, type ReadyAgent } from './loadAgent';
import { CommandKeys, type CmaWebClient } from '../api/client';
import type { AgentDetail, AgentLiveEvent } from '../api/types';
import { accessCheckedInputAvailability, useSandboxInput } from './sandboxInput';
import { ConversationHydration } from './transport/hydration';
import { useRetainedAgentState } from './retainedState';
import {
  observeApprovalProjection,
  approvalProjectionView,
} from './transport/approvalProjectionObserver';
import { followV2Agent } from './transport/replay';
import { discardOpeningReads } from './transport/openingReads';
import { noteTerminalProjection } from './transport/terminalTiming';
import { useAgentActions } from './actions';
import { lifecycleCommands, sameStopResponse } from './lifecycleCommands';
import { useAgentActionError, useAgentIdentityChange } from './actionError';
import { useStopObservation } from './transport/useStopObservation';
import { useFirstReplyStop } from './transport/firstReplyStop';
import { completedInterruptTarget, confirmOrdinaryInput } from './transport/interruption';
import { useQueuedInputs } from './transport/queuedInputsStatus';
import { usePresentedAgent, usePresentedRetainedInputs } from './presentation';
import { confirmLiveActivity } from './activityStatus';
import { useAgentSummary } from './useAgentSummary';
import { usePageFocused } from '../data/pageFocus';
import { useReadRuntime } from '../data/readScheduler';
import type { AgentCommand, AgentController, AgentControllerOptions } from './controllerTypes';
export type { AgentCommand, AgentController } from './controllerTypes';
export type { AgentResourceState, ApprovalDecision } from './controllerTypes';
export function useAgentController(
  client: CmaWebClient,
  agentId: string | undefined,
  options: AgentControllerOptions = {},
): AgentController {
  const { suspended, lineage, retained } = useControllerMode(client, agentId, options);
  const runtime = useReadRuntime();
  const [revision, setRevision] = useState(0);
  const [replayRevision, setReplayRevision] = useState(0);
  const [queueReconnectRevision, setQueueReconnectRevision] = useState(0);
  const [, setRequestRevision] = useState(0);
  const preparationHint = useRef<(() => void) | undefined>(undefined);
  const [pending, setPending] = useState<AgentCommand>();
  const [actionError, setActionError, recoverInputError] = useAgentActionError();
  const actionAbortRef = useRef<AbortController | undefined>(undefined);
  const actionKindRef = useRef<AgentCommand | undefined>(undefined);
  const settleStop = useCallback(
    (retired: boolean) => {
      if (actionKindRef.current === 'interrupt') {
        actionAbortRef.current?.abort();
        actionAbortRef.current = undefined;
        actionKindRef.current = undefined;
        setPending(undefined);
      }
      if (retired && actionKindRef.current === undefined)
        setActionError((current) => (isAgentAccessIssue(current) ? current : undefined));
    },
    [setActionError],
  );
  const [state, setState, stateRef] = useRetainedAgentState(
    client,
    options.viewerId,
    agentId,
    settleStop,
  );
  const {
    inputAvailability,
    resourceAvailability,
    progressObservation,
    verifyInput,
    observeTerminal,
    refreshParent,
  } = useSandboxInput(
    client,
    suspended ? undefined : agentId,
    state.status === 'ready' && state.detail.id === agentId
      ? state.detail.sandbox.id
      : lineage?.sandboxId,
    state.status === 'ready' &&
      state.detail.id === agentId &&
      state.detail.status === 'starting' &&
      state.v2 !== undefined,
    state.status === 'ready' && state.detail.id === agentId && state.v2 !== undefined
      ? state.detail.bootstrap
      : undefined,
    options.viewerId,
    options.viewerId !== undefined &&
      (state.status === 'ready' && state.detail.id === agentId
        ? state.v2 !== undefined
        : lineage !== undefined),
  );
  const conversation =
    state.status === 'ready' && state.detail.id === agentId ? state.conversation : undefined;
  // Another tab can resume a Machine without arming this tab's paused-send observation.
  const onMachineResume = useEffectEvent((detail: AgentDetail) => {
    const parent = progressObservation?.sandbox;
    if (
      !suspended &&
      detail.desktop &&
      detail.id === agentId &&
      options.viewerId !== undefined &&
      resourceAvailability.state === 'paused' &&
      progressObservation?.stale === false &&
      parent?.id === detail.sandbox.id &&
      parent.owner === options.viewerId
    )
      refreshParent();
  });
  const terminal = conversation?.lastClosedResponse;
  useLayoutEffect(() => observeTerminal(terminal), [observeTerminal, terminal]);
  const activeTurn = conversation?.activeRunId !== undefined;
  const responseTarget = activeTurn ? conversation?.responseBinding : undefined;
  const [streamError, setStreamError] = useState<string>();
  const [keys] = useState(() => new CommandKeys());
  const replayAbortRef = useRef<AbortController | undefined>(undefined);
  const liveCursor = useRef(0);
  const hydration = useRef(new ConversationHydration());
  const onIdentityChange = useAgentIdentityChange(
    actionAbortRef,
    replayAbortRef,
    setPending,
    setActionError,
    setStreamError,
    setState,
  );
  const hierarchyChanged = useRef(options.onHierarchyChange);
  useEffect(() => {
    hierarchyChanged.current = options.onHierarchyChange;
  }, [options.onHierarchyChange]);
  const summary = options.summary;
  const detail = state.status === 'ready' ? state.detail : undefined;
  useAgentSummary(agentId, detail, summary, setState);
  const applyLive = useCallback(
    (event: AgentLiveEvent) => {
      if (agentId === undefined) return;
      setState((current) => {
        if (current.status !== 'ready' || current.detail.id !== agentId) return current;
        const conversation = hydration.current.apply(
          current.conversation,
          event,
          agentId,
          current.historyLoading === true || current.historyUnavailable === true,
        );
        liveCursor.current = conversation.cursor;
        return { ...current, conversation };
      });
    },
    [agentId, setState],
  );
  const reload = useCallback(() => {
    if (agentReadRetryAt(stateRef.current) > Date.now()) return;
    // An explicit retry requires fresh history even when navigation warmed the Agent.
    if (agentId !== undefined) discardOpeningReads(client, agentId);
    setActionError(undefined);
    setStreamError(undefined);
    setState(agentId === undefined ? { status: 'idle' } : { status: 'loading' });
    setRevision((value) => value + 1);
  }, [client, agentId, setState, stateRef, setActionError]);
  const { refreshDetail, metadataVersion } = useAgentDetailRefresh({
    client,
    agentId,
    viewerId: options.viewerId,
    suspended,
    revision,
    lineage,
    ready: state.status === 'ready',
    stateRef,
    setState,
    reload,
    onIdentityChange,
  });
  useOpenAgent({
    agentId,
    viewerId: options.viewerId,
    client,
    lineage,
    revision,
    setActionError,
    setPending,
    setState,
    setStreamError,
    stateRef,
    suspended,
    streamError,
    metadataVersion,
    hydration,
    liveCursorRef: liveCursor,
    actionAbortRef,
    replayAbortRef,
  });
  const historyUnavailable =
    state.status === 'ready' && state.detail.id === agentId && state.historyUnavailable === true;
  const historyLoading =
    state.status === 'ready' && state.detail.id === agentId && state.historyLoading === true;
  const historyIncomplete = historyLoading || historyUnavailable;
  const controlReady = controlReadiness.controlBaselineReady(state, agentId, suspended);
  const selectedV2 = state.status === 'ready' && state.detail.id === agentId ? state.v2 : undefined;
  const v2 = suspended ? undefined : selectedV2;
  const legacyVisible = usePageFocused();
  const { controlStatus, stop } = useStopObservation(
    v2,
    responseTarget,
    stateRef,
    onIdentityChange,
    reload,
    pending,
  );
  const replayEnabled =
    !suspended &&
    agentId !== undefined &&
    state.status === 'ready' &&
    state.detail.id === agentId &&
    (state.v2 === undefined
      ? legacyVisible && (state.replayReady === true || !historyIncomplete)
      : state.conversation.agentCursor !== undefined) &&
    (state.v2 !== undefined || (pending !== 'send' && pending !== 'approval'));
  const provisioning =
    !suspended &&
    state.status === 'ready' &&
    state.detail.id === agentId &&
    !historyIncomplete &&
    (state.detail.status === 'starting' ||
      (state.detail.firstMessage !== undefined &&
        !['completed', 'failed', 'recovery_required'].includes(state.detail.firstMessage.state)));
  const setupAuthority = usePreparationProgress({
    agentId,
    client,
    pending,
    provisioning,
    stateRef,
    setState,
    setActionError,
    liveCursor,
    hierarchyChanged,
    onIdentityChange,
    hintRef: preparationHint,
    authority: options,
  });
  useEffect(() => {
    if (!replayEnabled || agentId === undefined) return;
    const controller = new AbortController();
    replayAbortRef.current = controller;
    queueMicrotask(() => {
      if (!controller.signal.aborted) setStreamError(undefined);
    });
    const after =
      stateRef.current.status === 'ready'
        ? stateRef.current.conversation.cursor
        : liveCursor.current;
    hydration.current.replayFrom(after);
    const replay =
      v2 === undefined
        ? client.replayAgent(agentId, {
            after,
            signal: controller.signal,
            onEvent: (event) => {
              if (!controller.signal.aborted) applyLive(event);
            },
          })
        : followV2Agent(
            v2,
            stateRef.current.status === 'ready' ? stateRef.current.conversation.agentCursor! : '',
            controller.signal,
            (frame) => {
              if (
                frame.type === 'cma.agent.event' &&
                frame.data.kind?.type === 'conversation_available'
              )
                preparationHint.current?.();
              const current = stateRef.current;
              if (current.status !== 'ready' || current.detail.id !== agentId)
                throw new Error('The Agent view no longer accepts live updates.');
              const conversation = hydration.current.applyV2(
                current.conversation,
                frame,
                agentId,
                current.historyLoading === true || current.historyUnavailable === true,
              );
              if (
                frame.type === 'cma.agent.event' &&
                frame.data.kind?.type === 'status_changed' &&
                frame.data.kind.from === 'paused' &&
                (frame.data.kind.to === 'ready' || frame.data.kind.to === 'working') &&
                conversation.cursor > current.conversation.cursor &&
                Date.parse(frame.data.appended_at) > Date.parse(current.detail.updatedAt)
              )
                onMachineResume(current.detail);
              noteTerminalProjection(current.conversation, conversation, frame, controller.signal);
              liveCursor.current = conversation.cursor;
              setState({
                ...current,
                conversation,
                activityRecheck: confirmLiveActivity(current.activityRecheck, conversation, frame),
              });
            },
            setStreamError,
            observeApprovalProjection(v2, agentId, controller.signal, stateRef, setState),
            stop,
            (signal) => v2.authorizeReplay(runtime, options.authEpoch ?? 0, signal),
            () => setQueueReconnectRevision((revision) => revision + 1),
          );
    void replay.catch((error: unknown) => {
      if (controller.signal.aborted || onIdentityChange(error)) return;
      setStreamError(`Live Agent updates are unavailable. ${errorMessage(error)}`);
    });
    return () => {
      controller.abort();
      if (replayAbortRef.current === controller) replayAbortRef.current = undefined;
    };
  }, [
    agentId,
    applyLive,
    client,
    replayEnabled,
    replayRevision,
    v2,
    setState,
    stateRef,
    onIdentityChange,
    stop,
    runtime,
    options.authEpoch,
  ]);
  useLayoutEffect(() => {
    return () => {
      const controller = actionAbortRef.current;
      controller?.abort();
      if (actionAbortRef.current === controller) {
        actionAbortRef.current = undefined;
        actionKindRef.current = undefined;
      }
    };
  }, [agentId, client, options.viewerId, suspended]);
  const applyAgentTitle = useAgentTitle(agentId, setState);
  const { run, command, recoverPending, initialSend } = useAgentActions({
    agentId: suspended ? undefined : agentId,
    client,
    historyIncomplete: historyIncomplete || suspended,
    commandsBlocked: !controlReady,
    activeTurn,
    inputAvailability,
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
  });
  const presented = usePresentedAgent(
    approvalProjectionView(state),
    summary,
    !suspended && streamError === undefined,
  );
  const legacy = client.agentTransport?.legacySession(
    suspended ? undefined : agentId,
    options.viewerId,
  );
  const retainedInputs = usePresentedRetainedInputs(
    v2,
    legacy,
    pending,
    onIdentityChange,
    recoverInputError,
  );
  const responseControls = useFirstReplyStop(
    state,
    controlReadiness.responseControlAvailability(state, agentId, suspended),
  );
  const queuedInputs = useQueuedInputs(
    selectedV2,
    controlReady,
    activeTurn,
    state.status === 'ready' ? queueObservationRevision(state.conversation) : '',
    onIdentityChange,
    selectedV2?.admittedInputCount,
    conversation?.messages,
    responseTarget,
    queueReconnectRevision,
  );
  const lifecycle = lifecycleCommands(client, command);
  return {
    retained,
    ...retainedInputs,
    queuedInputs: v2 === undefined ? undefined : queuedInputs,
    ...controlStatus,
    controlBaselineReady: controlReady,
    responseControls,
    controlsUnavailable: controlReadiness.controlsUnavailable(state, v2 !== undefined, suspended),
    recoverPending: v2 === undefined && legacy === undefined ? undefined : recoverPending,
    state: presented,
    inputAvailability: accessCheckedInputAvailability(inputAvailability, suspended),
    resourceAvailability: suspended
      ? { state: 'unavailable', notice: 'Agent access is being checked. Live resources are held.' }
      : resourceAvailability,
    progressObservation,
    setupAuthority,
    pending,
    initialSendPending: pending === 'send' && initialSend === 'send',
    stopRequest:
      (pending === 'send' || pending === 'interrupt') &&
      typeof initialSend === 'object' &&
      initialSend.responseId === responseTarget?.responseId &&
      initialSend.commandId === responseTarget.commandId &&
      initialSend.turnSequence === responseTarget.turnSequence
        ? 'stopping'
        : controlStatus.stopRequest,
    actionError: actionError ?? streamError,
    streamError,
    reload,
    refreshDetail,
    applyAgentTitle,
    clearActionError: () => {
      setActionError(undefined);
      setStreamError(undefined);
    },
    send: (content, onAccepted, onReceiptObserved, onRefused, answerContext) =>
      run(content, onAccepted, onReceiptObserved, onRefused, 'send', undefined, answerContext),
    steer:
      v2 === undefined
        ? undefined
        : (content, onAccepted, onReceiptObserved, onRefused) =>
            run(content, onAccepted, onReceiptObserved, onRefused, 'steer'),
    interruptWithMessage:
      v2 === undefined
        ? undefined
        : async (content, onAccepted, onReceiptObserved, onRefused, onOrdinaryInput) => {
            if (!sameStopResponse(state, stateRef.current)) {
              if (!completedInterruptTarget(state, stateRef.current)) return onRefused?.();
              return run(content, onAccepted, onReceiptObserved, onRefused, 'send', {
                confirm: () => confirmOrdinaryInput(state, stateRef.current, onOrdinaryInput),
              });
            }
            await run(content, onAccepted, onReceiptObserved, onRefused, 'interrupt', {
              notify: onOrdinaryInput,
            });
          },
    approve: (approvalId, decision) => run({ id: approvalId, decision }),
    ...lifecycle,
    interrupt: async () => {
      if (sameStopResponse(state, stateRef.current)) await lifecycle.interrupt();
    },
    interruptForControl: async () => {
      if (!sameStopResponse(state, stateRef.current))
        throw new Error('This response is no longer active.');
      await lifecycle.interruptForControl();
    },
  };
}
