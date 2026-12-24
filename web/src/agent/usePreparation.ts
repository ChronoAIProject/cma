import { useEffect, useEffectEvent, useMemo } from 'react';
import type { CmaWebClient } from '../api/client';
import { WorkspaceReadUnavailable } from '../api/rest/workspaceRead';
import { readSandboxHistory } from '../sandbox/eventHistory';
import type { AgentControllerOptions, AgentResourceState } from './controllerTypes';
import { WORKSPACE_READ_RECONNECTING } from './controllerError';
import { DueRead, isPreparing, type LiveAgent, type PreparationView } from './live';
import { transientReadFailure } from './loadAgent';
import { retrySchedule } from './transport/readRetry';

const PREPARATION_RECONNECTING = 'Preparation progress could not be refreshed. Reconnecting.';
const EVENTS_RETRY_MS = 5000;

/** Proves that this account could read the Agent at that time. */
export interface SetupAuthority {
  readonly scope: {
    readonly client: CmaWebClient;
    readonly agentId: string;
    readonly viewerId: string;
    readonly authEpoch: number;
  };
  readonly startedAt: number;
}

/**
 * What an Agent that is being prepared changes outside its conversation: the events of its
 * Sandbox, the sidebar, and what the page says about the progress.
 */
export function usePreparation({
  client,
  live,
  state,
  preparation: { read, step, failure },
  epoch,
  permitted,
  options: { viewerId, authEpoch, onHierarchyChange },
}: {
  readonly client: CmaWebClient;
  readonly live: LiveAgent;
  readonly state: AgentResourceState;
  readonly preparation: PreparationView;
  readonly epoch: number;
  readonly permitted: boolean;
  readonly options: AgentControllerOptions;
}) {
  const detail = state.status === 'ready' ? state.detail : undefined;
  const sandboxId = detail?.sandbox.id;
  const events = useMemo(
    () => (sandboxId === undefined ? undefined : sandboxEvents(client, live, sandboxId)),
    [client, live, sandboxId],
  );
  useEffect(() => {
    events?.permit(permitted);
    return () => events?.permit(false);
  }, [events, permitted]);
  useEffect(() => {
    if (step) events?.request();
  }, [events, step]);
  const refreshHierarchy = useEffectEvent(() => onHierarchyChange?.());
  const reached = step?.status;
  useEffect(() => {
    if (reached !== undefined && reached !== 'starting') refreshHierarchy();
  }, [reached]);

  const preparing = permitted && detail !== undefined && isPreparing(detail);
  const agentId = detail?.id;
  const setupAuthority = useMemo((): SetupAuthority | undefined => {
    if (agentId === undefined || viewerId === undefined || authEpoch === undefined) return;
    if (!preparing || read?.epoch !== epoch) return;
    return { scope: { client, agentId, viewerId, authEpoch }, startedAt: read.startedAt };
  }, [preparing, read, epoch, client, agentId, viewerId, authEpoch]);
  if (!preparing || failure === undefined) return { setupAuthority };
  return {
    setupAuthority,
    preparationError:
      failure instanceof WorkspaceReadUnavailable
        ? WORKSPACE_READ_RECONNECTING
        : PREPARATION_RECONNECTING,
  };
}

function sandboxEvents(client: CmaWebClient, live: LiveAgent, sandboxId: string) {
  let failures = 0;
  return new DueRead(async (signal) => {
    const { state } = live.snapshot();
    const known = state.status === 'ready' ? state.sandboxEvents : undefined;
    try {
      const events = await readSandboxHistory(client, sandboxId, signal, known);
      failures = 0;
      live.update((current) =>
        current.status === 'ready' ? { ...current, sandboxEvents: events } : current,
      );
    } catch (error) {
      if (signal.aborted || live.identityChanged(error) || !transientReadFailure(error)) return;
      return retrySchedule(error, ++failures, EVENTS_RETRY_MS).next;
    }
  });
}
