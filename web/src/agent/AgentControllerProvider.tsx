import { createContext, use, useMemo, type ReactNode } from 'react';
import type { CmaWebClient } from '../api/client';
import type { AgentDetail } from '../api/types';
import type { ActivityStatus } from './activityStatus';
import { useAgentController } from './controller';
import type {
  AgentController,
  AgentControllerOptions,
  AgentResourceState,
} from './controllerTypes';
import { LiveAgentContext } from './live';

/** The Agent facts page layout depends on. It keeps its identity while a response streams. */
export interface AgentShell {
  readonly status: AgentResourceState['status'];
  /** Present only while the status is ready. */
  readonly detail?: AgentDetail;
  readonly retained: boolean;
  readonly activityStatus?: ActivityStatus;
  /** Absent until the visible history is complete. */
  readonly latestTurnId?: string;
  readonly refreshDetail: () => void;
}

const OpenControllerContext = createContext<AgentController | undefined>(undefined);
const AgentShellContext = createContext<AgentShell | undefined>(undefined);

function required<T>(value: T | undefined): T {
  if (value === undefined) throw new Error('This view must be inside AgentControllerProvider.');
  return value;
}

/** Everything about the selected Agent. Readers render on every streamed update. */
export const useOpenController = () => required(use(OpenControllerContext));
/** What the surrounding page needs. Readers do not render for streamed text. */
export const useAgentShell = () => required(use(AgentShellContext));

function useShell({ state, retained, refreshDetail }: AgentController): AgentShell {
  const { status } = state;
  const ready = state.status === 'ready' ? state : undefined;
  const detail = ready?.detail;
  const activityStatus = ready?.activityStatus;
  const latestTurnId =
    ready?.historyLoading || ready?.historyUnavailable
      ? undefined
      : ready?.conversation.latestTurnId;
  const isRetained = retained !== undefined;
  return useMemo(
    () => ({ status, detail, retained: isRetained, activityStatus, latestTurnId, refreshDetail }),
    [status, detail, isRetained, activityStatus, latestTurnId, refreshDetail],
  );
}

/** Owns the selected Agent's controller below the page, so streaming never renders its parent. */
export function AgentControllerProvider({
  client,
  agentId,
  options,
  children,
}: {
  readonly client: CmaWebClient;
  readonly agentId: string | undefined;
  readonly options: AgentControllerOptions;
  readonly children: ReactNode;
}) {
  const controller = useAgentController(client, agentId, options);
  return (
    <AgentShellContext value={useShell(controller)}>
      <LiveAgentContext value={controller.live}>
        <OpenControllerContext value={controller}>{children}</OpenControllerContext>
      </LiveAgentContext>
    </AgentShellContext>
  );
}
