import type { AgentStatus } from '../api/types';
import { sandboxChildStatus } from '../sandbox/lifecycle';
import type { SandboxStatusObservation } from '../sandbox/presentation';
import { currentExternalApproval } from './externalApproval';
import type { ConversationState } from './model';
import { stopNeedsAttention, type StopDisplay } from './transport/stopPresentation';

export type TurnAvailability = 'available' | 'unconfirmed' | 'covered';
export type TurnStatus = 'activity' | 'unconfirmed' | 'stopping' | 'covered';

export function turnStatus(
  conversation: ConversationState,
  availability: TurnAvailability = 'available',
  stopping = false,
): TurnStatus {
  const runId = conversation.activeRunId;
  if (runId === undefined || availability === 'covered' || conversation.turnOutcomes?.[runId])
    return 'covered';
  // A live-gap notice says some live text may be missing, not that the turn
  // stopped: its activity row and Stop feedback stay, on recorded state.
  if (
    currentExternalApproval(conversation) ||
    conversation.approvals.some(
      (item) => item.source !== 'external' && item.runId === runId && item.decision === undefined,
    )
  )
    return 'covered';
  if (stopping && availability === 'available') return 'stopping';
  return availability === 'unconfirmed' ? 'unconfirmed' : 'activity';
}

export function turnShowsStop(status: TurnStatus, stop?: StopDisplay): boolean {
  return (
    status === 'stopping' ||
    (status !== 'covered' && !!stop && (!('onCheckStatus' in stop) || stopNeedsAttention(stop)))
  );
}

export function ownerTurnAvailability(
  sandbox: SandboxStatusObservation,
  status: AgentStatus,
  alreadyExplained: boolean,
  unconfirmed: boolean,
): TurnAvailability {
  const effective = sandboxChildStatus(sandbox, status);
  if (alreadyExplained || !['ready', 'working', 'waiting_approval'].includes(effective))
    return 'covered';
  return unconfirmed || effective === 'waiting_approval' ? 'unconfirmed' : 'available';
}
