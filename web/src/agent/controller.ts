import * as controlReadiness from './controlReadiness';
import { useAgentTitle } from './useAgentTitle';
import { usePreparation } from './usePreparation';
import { queueObservationRevision } from './queueObservationRevision';
import {
  useCallback,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { useControllerMode } from './controllerMode';
import { agentReadRetryAt, errorMessage, streamNotice } from './controllerError';
import { CommandKeys, type CmaWebClient } from '../api/client';
import type { AgentDetail } from '../api/types';
import { accessCheckedInputAvailability, useSandboxInput } from './sandboxInput';
import { useSelectedAgent, type LiveAgent, type StreamView } from './live';
import { discardOpeningReads } from './transport/openingReads';
import { useAgentActions } from './actions';
import { sameStopResponse } from './useStopCommands';
import { useAgentActionError } from './actionError';
import { useStopObservation } from './transport/useStopObservation';
import { useStopAvailability } from './transport/firstReplyStop';
import { completedInterruptTarget, confirmOrdinaryInput } from './transport/interruption';
import { useQueuedInputs } from './transport/queuedInputsStatus';
import { usePresentedAgent, usePresentedRetainedInputs } from './presentation';
import { useAgentSummary } from './useAgentSummary';
import { usePageObserved } from '../data/readScheduler';
import { useResourceAuthority } from '../data/resourceQuery';
import type { AgentCommand, AgentController, AgentControllerOptions } from './controllerTypes';
export type { AgentCommand, AgentController } from './controllerTypes';
export type { AgentResourceState, ApprovalDecision } from './controllerTypes';
export function useAgentController(
  client: CmaWebClient,
  agentId: string | undefined,
  options: AgentControllerOptions = {},
): AgentController & { readonly live: LiveAgent } {
  const { suspended, lineage, retained } = useControllerMode(client, agentId, options);
  const [, setRequestRevision] = useState(0);
  const [pending, setPending] = useState<AgentCommand>();
  const [actionError, setActionError, recoverInputError] = useAgentActionError();
  const actionAbortRef = useRef<AbortController | undefined>(undefined);
  const actionKindRef = useRef<AgentCommand | undefined>(undefined);
  const { epoch, enabled } = useResourceAuthority();
  const observed = usePageObserved();
  const access = useMemo(
    () => (suspended || !observed ? undefined : { epoch, place: lineage, checking: !enabled }),
    [suspended, enabled, observed, epoch, lineage],
  );
  const {
    agent: live,
    state,
    stop: stopState,
    stream,
    reconnects,
    renewals,
    resumedAt,
    preparation,
    stateRef,
  } = useSelectedAgent(client, options.viewerId, agentId, access);
  const { update: setState, identityChanged: onIdentityChange, refreshDetails } = live;
  const {
    inputAvailability,
    resourceAvailability,
    progressObservation,
    requireInputProof,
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
    state.status === 'ready' && state.detail.id === agentId
      ? state.detail.sandbox.status
      : undefined,
  );
  const conversation =
    state.status === 'ready' && state.detail.id === agentId ? state.conversation : undefined;
  // Another tab can resume a Machine without arming this tab's paused-send observation.
  const onMachineResume = useEffectEvent((resumedAt: string, detail: AgentDetail) => {
    const parent = progressObservation?.sandbox;
    if (
      !suspended &&
      Date.parse(resumedAt) > Date.parse(detail.updatedAt) &&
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
  useEffect(() => {
    const current = stateRef.current;
    if (resumedAt !== undefined && current.status === 'ready')
      onMachineResume(resumedAt, current.detail);
  }, [resumedAt, stateRef]);
  const terminal = conversation?.lastClosedResponse;
  useLayoutEffect(() => observeTerminal(terminal), [observeTerminal, terminal]);
  const activeTurn = conversation?.activeRunId !== undefined;
  const responseTarget = activeTurn ? conversation?.responseBinding : undefined;
  /** What a person has dismissed. The next loss or failure is another one and is shown again. */
  const [hidden, hide] = useState<{ stream?: StreamView; preparation?: unknown }>({});
  const streamError = stream === hidden.stream ? undefined : streamNotice(stream);
  const [keys] = useState(() => new CommandKeys());
  const failed = state.status === 'error';
  useEffect(() => {
    if (!failed) return;
    actionAbortRef.current?.abort();
    setActionError(undefined);
  }, [failed, setActionError]);
  // What an earlier visit left behind says nothing about this one.
  const [visit, setVisit] = useState({ live, epoch });
  if (visit.live !== live || visit.epoch !== epoch) {
    setVisit({ live, epoch });
    setPending(undefined);
    setActionError(undefined);
  }
  // Losing access has ended every action, so none is waiting when access is back.
  const [wasSuspended, setWasSuspended] = useState(suspended);
  if (suspended !== wasSuspended) {
    setWasSuspended(suspended);
    if (!suspended) setPending(undefined);
  }
  const summary = options.summary;
  const detail = state.status === 'ready' ? state.detail : undefined;
  useAgentSummary(agentId, detail, summary, setState);
  const reload = useCallback(() => {
    if (agentReadRetryAt(stateRef.current) > Date.now()) return;
    // An explicit retry requires fresh history even when navigation warmed the Agent.
    if (agentId !== undefined) discardOpeningReads(client, agentId);
    setActionError(undefined);
    live.reload();
  }, [client, agentId, live, stateRef, setActionError]);
  const historyUnavailable =
    state.status === 'ready' && state.detail.id === agentId && state.historyUnavailable === true;
  const historyLoading =
    state.status === 'ready' && state.detail.id === agentId && state.historyLoading === true;
  const historyIncomplete = historyLoading || historyUnavailable;
  const controlReady = controlReadiness.controlBaselineReady(state, agentId, suspended);
  const selectedV2 = state.status === 'ready' && state.detail.id === agentId ? state.v2 : undefined;
  const v2 = suspended ? undefined : selectedV2;
  const controlNotice = useStopObservation(
    live,
    v2,
    responseTarget,
    stateRef,
    onIdentityChange,
    pending,
    renewals,
  );
  const { setupAuthority, preparationError } = usePreparation({
    client,
    agentId,
    preparation,
    hidden: hidden.preparation,
    epoch,
    permitted: access !== undefined && !access.checking,
    options,
  });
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
  const {
    run,
    restart,
    stop: stopActions,
    recoverPending,
    initialSend,
  } = useAgentActions({
    agentId: suspended ? undefined : agentId,
    client,
    historyIncomplete: historyIncomplete || suspended,
    commandsBlocked: !controlReady,
    activeTurn,
    inputAvailability,
    requireInputProof,
    verifyInput,
    actionAbortRef,
    actionKindRef,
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
    displayed: state,
  });
  const presented = usePresentedAgent(state, summary);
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
    renewals,
  );
  useStopAvailability(
    state,
    controlReadiness.responseControlAvailability(state, agentId, suspended),
    live.report,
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
    reconnects,
  );
  return {
    live,
    retained,
    ...retainedInputs,
    queuedInputs: v2 === undefined ? undefined : queuedInputs,
    controlNotice,
    controlBaselineReady: controlReady,
    stop: stopState,
    controlsUnavailable: controlReadiness.controlsUnavailable(state, v2 !== undefined, suspended),
    recoverPending: v2 === undefined && legacy === undefined ? undefined : recoverPending,
    state: presented,
    inputAvailability: accessCheckedInputAvailability(inputAvailability, suspended),
    resourceAvailability: suspended
      ? { state: 'unavailable', notice: 'Agent access is being checked. Live resources are held.' }
      : resourceAvailability,
    progressObservation,
    setupAuthority,
    pending: pending ?? (state.status === 'ready' && state.restarting ? 'restart' : undefined),
    initialSendPending: pending === 'send' && initialSend,
    actionError: actionError ?? preparationError ?? streamError,
    streamError,
    reload,
    refreshDetail: refreshDetails,
    applyAgentTitle,
    clearActionError: () => {
      setActionError(undefined);
      hide({ stream, preparation: preparation.failure });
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
    restart,
    ...stopActions,
  };
}
