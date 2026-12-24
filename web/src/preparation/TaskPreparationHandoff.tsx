import { useMemo, useState, type RefObject } from 'react';
import type { AgentLifecycleOperationView, CmaWebClient } from '../api/client';
import type { AgentShell } from '../agent/AgentControllerProvider';
import type { AgentAccessValue } from '../resources/agentAccess';
import type { AuthorizedRead } from '../data/authorizedTypes';
import { usePreparationDisclosure } from './usePreparationDisclosure';

interface PreparationRoute {
  readonly client: CmaWebClient;
  readonly viewerId: string;
  readonly authEpoch: number;
  readonly agentId?: string;
}

/** Carry Task Home's last confirmed progress through the first destination read. */
export function useTaskPreparationHandoff(
  route: PreparationRoute,
  {
    accessUncertain,
    access,
    agent,
  }: {
    readonly accessUncertain: boolean;
    readonly access: AuthorizedRead<AgentAccessValue>;
    readonly agent: AgentShell;
  },
  rootRef: RefObject<HTMLElement | null>,
) {
  const { client, viewerId, authEpoch, agentId } = route;
  const scope = useMemo(
    () => ({ client, viewerId, authEpoch, agentId }),
    [client, viewerId, authEpoch, agentId],
  );
  const [handoff, setHandoff] = useState<{
    client: CmaWebClient;
    viewerId: string;
    authEpoch: number;
    operation: AgentLifecycleOperationView;
    composerHeight?: number;
  }>();
  const matchingHandoff =
    handoff?.client === client &&
    handoff.viewerId === viewerId &&
    handoff.authEpoch === authEpoch &&
    agentId !== undefined &&
    handoff.operation.agent_id === agentId
      ? handoff
      : undefined;
  const canObserve =
    !accessUncertain &&
    access.status !== 'error' &&
    (access.status !== 'ready' || access.value.detail.access !== 'shared') &&
    !agent.retained;
  const { detail } = agent;
  const opening =
    canObserve &&
    (agent.status === 'idle' ||
      agent.status === 'loading' ||
      (detail !== undefined && detail.id !== agentId));
  const firstMessage = detail?.firstMessage;
  const observingSetup =
    opening ||
    detail?.status === 'starting' ||
    (firstMessage?.purpose === 'task' && firstMessage.state === 'queued');
  const disclosure = usePreparationDisclosure(
    scope,
    rootRef,
    agentId !== undefined && observingSetup,
  );
  const finished = detail !== undefined && detail.id === agentId && !observingSetup;
  if (handoff && (!matchingHandoff || finished)) setHandoff(undefined);
  return {
    retain(operation: AgentLifecycleOperationView, composerHeight?: number) {
      setHandoff({ client, viewerId, authEpoch, operation, composerHeight });
    },
    operation: opening ? matchingHandoff?.operation : undefined,
    fallback: canObserve && !finished ? matchingHandoff?.operation : undefined,
    composerHeight: canObserve ? matchingHandoff?.composerHeight : undefined,
    disclosure,
  };
}
