import type { AgentSummary } from '../api/types';
import type { ReadyAgent } from './loadAgent';
import { currentAgentSnapshot, currentAgentStatus } from './status';
import { currentExternalApproval } from './externalApproval';

export type ActivityStatus =
  'loading' | 'unknown' | 'working' | 'waiting_approval' | 'completed' | 'failed' | 'interrupted';

/** Display evidence only; resource status still owns command eligibility. */
export function observedActivity(
  state: ReadyAgent,
  summary?: AgentSummary,
): ActivityStatus | undefined {
  const { detail, conversation } = state;
  const status = currentAgentStatus(detail, conversation, summary);
  if (status !== 'ready' && status !== 'working' && status !== 'waiting_approval') return undefined;
  const latestTurn = conversation.latestTurnId;
  if (
    status === 'ready' &&
    conversation.activeRunId === undefined &&
    latestTurn !== undefined &&
    conversation.turnOutcomes?.[latestTurn] === 'interrupted' &&
    ((!state.historyLoading && !state.historyUnavailable) ||
      conversation.previewThrough === conversation.cursor) &&
    Date.parse(conversation.turnTiming?.[latestTurn]?.finishedAt ?? '') >=
      Date.parse(currentAgentSnapshot(detail, summary).updatedAt)
  )
    return 'interrupted';
  if (state.historyLoading) return 'loading';
  if (state.historyUnavailable) return 'unknown';
  if (currentExternalApproval(conversation)) return 'waiting_approval';
  const runId = conversation.activeRunId ?? conversation.latestTurnId;
  if (runId === undefined) return undefined;
  const timing = conversation.turnTiming?.[runId];
  const active = conversation.activeRunId !== undefined;
  const at = active ? timing?.startedAt : timing?.finishedAt;
  if (!(Date.parse(at ?? '') > Date.parse(currentAgentSnapshot(detail, summary).updatedAt)))
    return undefined;
  if (active) return status === 'waiting_approval' ? 'waiting_approval' : 'working';
  return conversation.turnOutcomes?.[runId];
}
