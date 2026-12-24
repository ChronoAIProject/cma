import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { agentDisplayTitle } from '../api/agentTitle';
import { feedbackRevision, useMessageFeedback } from './useMessageFeedback';
import type { AgentResourceState } from './controllerTypes';
import { useAgentConnectionReadiness } from './connectionReadiness';
import { useAgentProvenance, useOwnerCreationLabel } from './provenance';
import { useAgentSource } from './source';

export function useOwnerAgentAccess({
  agentId,
  viewerId,
  lifecycleClient,
  accessUncertain = false,
  accessAuthorized = false,
  recheckingDeliveries = false,
  controller,
}: AgentSurfaceProps) {
  const state: AgentResourceState =
    controller.state.status === 'ready' && controller.state.detail.id !== agentId
      ? { status: 'loading' }
      : controller.state;
  useDocumentTitle(state.status === 'ready' ? agentDisplayTitle(state.detail) : undefined, 'task');
  const ready = state.status === 'ready';
  const source = useAgentSource(agentId, ready && !accessUncertain);
  const provenance = useAgentProvenance(agentId, ready && !accessUncertain);
  const owner = controller.progressObservation?.sandbox.owner;
  const originLabel = useOwnerCreationLabel(provenance, owner, ready);
  const ownerMismatch = viewerId !== undefined && owner !== undefined && viewerId !== owner;
  const readOnly = accessUncertain || ownerMismatch;
  const cursor = ready ? feedbackRevision(state.conversation) : undefined;
  const feedback = useMessageFeedback(
    agentId,
    viewerId,
    !ownerMismatch,
    cursor,
    !readOnly && cursor !== undefined,
  );
  const connection = useAgentConnectionReadiness(
    agentId,
    viewerId,
    lifecycleClient,
    !readOnly && (ready || (accessAuthorized && state.status !== 'error')),
  );
  const streamAccess = {
    client: lifecycleClient,
    agentId,
    viewerId,
    authorized: !accessUncertain && accessAuthorized,
    recheckingDeliveries,
    deliveryOwnerMismatch: ownerMismatch || connection.ownerMismatch,
  };
  return {
    state,
    source,
    provenance,
    originLabel,
    owner,
    ownerMismatch,
    readOnly,
    connection,
    feedback,
    streamAccess,
  };
}
