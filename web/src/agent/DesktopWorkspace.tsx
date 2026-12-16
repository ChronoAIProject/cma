import type { AgentDetail } from '../api/types';
import type { AgentController } from './controllerTypes';

/** Match the public desktop service's runtime availability gate. */
export function desktopRuntimeReady(detail: Pick<AgentDetail, 'status' | 'sandbox'>) {
  return (
    detail.sandbox.status === 'active' &&
    ['starting', 'ready', 'working', 'waiting_approval'].includes(detail.status)
  );
}

/** A live parent can outpace the Agent snapshot after a message-driven resume. */
export function desktopResumeRefresh(
  {
    progressObservation,
    resourceAvailability,
    refreshDetail,
  }: Pick<AgentController, 'progressObservation' | 'resourceAvailability' | 'refreshDetail'>,
  agentId: string | undefined,
  viewerId: string,
  detail?: AgentDetail,
) {
  const sandbox = progressObservation?.sandbox;
  if (
    !detail?.desktop ||
    detail.id !== agentId ||
    progressObservation?.stale !== false ||
    sandbox?.id !== detail.sandbox.id ||
    sandbox.owner !== viewerId ||
    resourceAvailability.state !== 'live' ||
    sandbox.status !== 'active' ||
    !sandbox.lifecycle ||
    sandbox.lifecycle.operation ||
    !sandbox.runtimeVersion?.trim() ||
    sandbox.runtimeVersion !== resourceAvailability.runtimeVersion
  )
    return;
  if (
    ['paused', 'reviving', 'active'].includes(detail.sandbox.status) &&
    ['paused', 'ready', 'working', 'waiting_approval'].includes(detail.status) &&
    !desktopRuntimeReady(detail)
  )
    return refreshDetail;
}
