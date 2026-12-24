import type { AgentResourceState } from '../controllerTypes';
import type { History, Place } from './connection';

export type Ready = Extract<AgentResourceState, { status: 'ready' }>;

export function isReady(state: AgentResourceState): state is Ready {
  return state.status === 'ready';
}

export function historyOf(state: Ready): History {
  return state.historyLoading ? 'loading' : state.historyUnavailable ? 'unavailable' : 'complete';
}

export function placeOf({ workspace, detail }: Ready): Place {
  return { workspaceId: workspace.id, sandboxId: detail.sandbox.id };
}
