import { useEffect, useEffectEvent, useMemo } from 'react';
import type { CmaWebClient } from '../api/client';
import { WorkspaceReadUnavailable } from '../api/rest/workspaceRead';
import type { AgentControllerOptions } from './controllerTypes';
import { WORKSPACE_READ_RECONNECTING } from './controllerError';
import type { PreparationView } from './live';

const PREPARATION_RECONNECTING = 'Preparation progress could not be refreshed. Reconnecting.';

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
 * What an Agent that is being prepared changes outside its conversation: the sidebar, and what the
 * page says about the progress.
 */
export function usePreparation({
  client,
  agentId,
  preparation: { active, read, step, failure },
  hidden,
  epoch,
  permitted,
  options: { viewerId, authEpoch, onHierarchyChange },
}: {
  readonly client: CmaWebClient;
  readonly agentId: string | undefined;
  readonly preparation: PreparationView;
  /** The failure whose notice a person has dismissed. */
  readonly hidden: unknown;
  readonly epoch: number;
  /** Whether the page has access now and does not ask for it again. */
  readonly permitted: boolean;
  readonly options: AgentControllerOptions;
}) {
  const refreshHierarchy = useEffectEvent(() => onHierarchyChange?.());
  const reached = step?.status;
  useEffect(() => {
    if (reached !== undefined && reached !== 'starting') refreshHierarchy();
  }, [reached]);

  const preparing = permitted && active;
  const setupAuthority = useMemo((): SetupAuthority | undefined => {
    if (agentId === undefined || viewerId === undefined || authEpoch === undefined) return;
    if (!preparing || read?.epoch !== epoch) return;
    return { scope: { client, agentId, viewerId, authEpoch }, startedAt: read.startedAt };
  }, [preparing, read, epoch, client, agentId, viewerId, authEpoch]);
  if (!preparing || failure === undefined || failure === hidden) return { setupAuthority };
  return {
    setupAuthority,
    preparationError:
      failure instanceof WorkspaceReadUnavailable
        ? WORKSPACE_READ_RECONNECTING
        : PREPARATION_RECONNECTING,
  };
}
