import { useState } from 'react';
import type { AgentLifecycleOperationView, CmaWebClient } from '../api/client';
import type { AgentController } from '../agent/controllerTypes';
import type { AgentAccessValue } from '../resources/agentAccess';
import type { AuthorizedRead } from '../resources/useAuthorizedRead';
import { derivePreparationView } from './preparationPresentation';
import { PreparationView } from './PreparationView';

interface PreparationRoute {
  readonly client: CmaWebClient;
  readonly viewerId: string;
  readonly authEpoch: number;
  readonly agentId?: string;
  readonly visible: boolean;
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
    readonly agent: AgentController;
  },
) {
  const { client, viewerId, authEpoch, agentId, visible } = route;
  const [handoff, setHandoff] = useState<{
    client: CmaWebClient;
    viewerId: string;
    authEpoch: number;
    operation: AgentLifecycleOperationView;
  }>();
  const opening =
    !accessUncertain &&
    access.status !== 'error' &&
    (access.status !== 'ready' || access.value.detail.access !== 'shared') &&
    !agent.retained &&
    (agent.state.status === 'idle' || agent.state.status === 'loading');
  const current =
    opening &&
    handoff?.client === client &&
    handoff.viewerId === viewerId &&
    handoff.authEpoch === authEpoch &&
    agentId !== undefined &&
    handoff.operation.agent_id === agentId
      ? handoff.operation
      : undefined;
  if (handoff && !current) setHandoff(undefined);
  return {
    retain(operation: AgentLifecycleOperationView) {
      setHandoff({ client, viewerId, authEpoch, operation });
    },
    view: current ? (
      <section className="agent-surface agent-preparation">
        <PreparationView
          model={derivePreparationView({
            receipt: { id: current.id },
            operation: current,
            agentId,
          })}
          motion={{ client, viewerId, authEpoch, visible, requestKey: current.id, agentId }}
        />
      </section>
    ) : undefined,
  };
}
