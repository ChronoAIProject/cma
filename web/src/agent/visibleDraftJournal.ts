import type { AgentResourceState } from './controller';
import type { AgentTransportJournal } from './transport/journal';

// A settled draft is local to this owner and Agent. Connection readiness
// governs message admission, while the journal's current epoch governs the
// display of the already saved local text.
export function visibleDraftJournal({
  accessAuthorized,
  ownerMismatch,
  readOnly,
  viewerId,
  state,
  agentId,
}: {
  readonly accessAuthorized: boolean;
  readonly ownerMismatch: boolean;
  readonly readOnly: boolean;
  readonly viewerId?: string;
  readonly state: AgentResourceState;
  readonly agentId: string;
}): AgentTransportJournal | undefined {
  if (
    accessAuthorized &&
    !ownerMismatch &&
    !readOnly &&
    viewerId !== undefined &&
    state.status === 'ready' &&
    state.detail.id === agentId &&
    state.v2?.owner === viewerId &&
    state.v2.journal.agentId === agentId
  ) {
    try {
      if (state.v2.journal.saved.selected() === 'responses_v2') return state.v2.journal;
    } catch {
      // An unavailable or superseded journal cannot supply a visible draft.
    }
  }
  return undefined;
}
