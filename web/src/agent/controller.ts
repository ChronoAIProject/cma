import * as controlReadiness from './controlReadiness';
import { useAgentTitle } from './useAgentTitle';
import { usePreparation } from './usePreparation';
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
import { actionNotice, errorMessage, streamNotice } from './controllerError';
import { CommandKeys, type CmaWebClient } from '../api/client';
import type { AgentDetail } from '../api/types';
import { accessCheckedInputAvailability, useSandboxInput } from './sandboxInput';
import { useSelectedAgent, type LiveAgent, type StreamView } from './live';
import { discardOpeningReads } from './transport/openingReads';
import { useAgentActions } from './actions';
import { useAgentMessages } from './useAgentMessages';
import { usePresentedAgent } from './presentation';
import { useAgentSummary } from './useAgentSummary';
import { usePageObserved } from '../data/readScheduler';
import { useResourceAuthority } from '../data/resourceQuery';
import type { AgentCommand, AgentController, AgentControllerOptions } from './controllerTypes';
import type { AgentV2Session } from './transport/client';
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
  const [actionError, setActionError] = useState<string>();
  const actionAbortRef = useRef<AbortController | undefined>(undefined);
  const { epoch, enabled } = useResourceAuthority();
  const observed = usePageObserved();
  const access = useMemo(
    () =>
      suspended ? undefined : { epoch, place: lineage, checking: !enabled, hidden: !observed },
    [suspended, enabled, observed, epoch, lineage],
  );
  const {
    agent: live,
    state,
    stop: stopState,
    actionProblem,
    stream,
    resumedAt,
    preparation,
    input,
    listUnreadable,
    stateRef,
  } = useSelectedAgent(client, options.viewerId, agentId, access);
  const { update: setState, identityChanged: onIdentityChange, refreshDetails } = live;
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
  /** What a person has dismissed. The next loss or failure is another one and is shown again. */
  const [hidden, hide] = useState<{ stream?: StreamView; preparation?: unknown }>({});
  const streamError = stream === hidden.stream ? undefined : streamNotice(stream);
  const [keys] = useState(() => new CommandKeys());
  const failed = state.status === 'error';
  useEffect(() => {
    if (failed) actionAbortRef.current?.abort();
  }, [failed]);
  const [hadFailed, setHadFailed] = useState(failed);
  if (failed !== hadFailed) {
    setHadFailed(failed);
    if (failed) setActionError(undefined);
  }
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
    // An explicit retry requires fresh history even when navigation warmed the Agent.
    if (agentId !== undefined) discardOpeningReads(client, agentId);
    if (live.reload()) setActionError(undefined);
  }, [client, agentId, live]);
  const historyUnavailable =
    state.status === 'ready' && state.detail.id === agentId && state.historyUnavailable === true;
  const historyLoading =
    state.status === 'ready' && state.detail.id === agentId && state.historyLoading === true;
  const historyIncomplete = historyLoading || historyUnavailable;
  const controlReady = controlReadiness.controlBaselineReady(state, agentId, suspended);
  const selectedV2 = state.status === 'ready' && state.detail.id === agentId ? state.v2 : undefined;
  const v2 = suspended ? undefined : selectedV2;
  const { setupAuthority, preparationError } = usePreparation({
    client,
    agentId,
    preparation,
    hidden: hidden.preparation,
    epoch,
    permitted: access !== undefined && !access.checking && !access.hidden,
    options,
  });
  useLayoutEffect(() => {
    return () => {
      const controller = actionAbortRef.current;
      controller?.abort();
      if (actionAbortRef.current === controller) actionAbortRef.current = undefined;
    };
  }, [agentId, client, options.viewerId, suspended]);
  const applyAgentTitle = useAgentTitle(agentId, setState);
  const messages = useAgentMessages({
    live,
    state,
    suspended,
    inputAvailability,
    verifyInput,
    setActionError,
  });
  const {
    approve,
    restart,
    stop: stopActions,
    recoverPending,
  } = useAgentActions({
    agentId: suspended ? undefined : agentId,
    client,
    historyIncomplete: historyIncomplete || suspended,
    commandsBlocked: !controlReady,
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
    displayed: state,
  });
  const presented = usePresentedAgent(state, summary);
  return {
    live,
    retained,
    input,
    listUnreadable,
    messages,
    pendingControl: v2 && hasUnansweredAction(v2),
    controlNotice: suspended ? undefined : actionNotice(actionProblem),
    controlBaselineReady: controlReady,
    stop: stopState,
    controlsUnavailable: controlReadiness.controlsUnavailable(state, v2 !== undefined, suspended),
    recoverPending: v2 && recoverPending,
    state: presented,
    inputAvailability: accessCheckedInputAvailability(inputAvailability, suspended),
    resourceAvailability: suspended
      ? { state: 'unavailable', notice: 'Agent access is being checked. Live resources are held.' }
      : resourceAvailability,
    progressObservation,
    setupAuthority,
    pending: pending ?? (controlReadiness.restartPending(state) ? 'restart' : undefined),
    actionError: actionError ?? preparationError ?? streamError,
    streamError,
    reload,
    accountChanged: live.accountChanged,
    refreshDetail: refreshDetails,
    applyAgentTitle,
    clearActionError: () => {
      setActionError(undefined);
      hide({ stream, preparation: preparation.failure });
    },
    approve,
    restart,
    ...stopActions,
  };
}

/** The record cannot be read any more once another account has signed in. */
function hasUnansweredAction({ journal }: AgentV2Session) {
  try {
    return journal.saved.readControl()?.commandId === null;
  } catch {
    return false;
  }
}
