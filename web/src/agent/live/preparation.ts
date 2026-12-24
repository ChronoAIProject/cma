import type { AgentDetail } from '../../api/types';

export function awaitsFirstMessage({ firstMessage }: AgentDetail) {
  return (
    firstMessage !== undefined &&
    !['completed', 'failed', 'recovery_required'].includes(firstMessage.state)
  );
}

/** Until then nobody but the server knows how far it is, so it is asked again and again. */
export function isPreparing(detail: AgentDetail) {
  return detail.status === 'starting' || awaitsFirstMessage(detail);
}

export function samePreparation(left: AgentDetail, right: AgentDetail) {
  return (
    left.status === right.status &&
    left.sandbox.status === right.sandbox.status &&
    JSON.stringify(left.firstMessage) === JSON.stringify(right.firstMessage)
  );
}

export function sameLocation(left: AgentDetail, right: AgentDetail) {
  return (
    left.id === right.id &&
    left.workspace.id === right.workspace.id &&
    left.sandbox.id === right.sandbox.id &&
    left.worktree.id === right.worktree.id
  );
}

export function preparationBackoff(attempt: number) {
  return Math.min(1000 * 2 ** Math.min(attempt, 3), 5000) * (0.9 + Math.random() * 0.2);
}
