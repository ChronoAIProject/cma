import type { AgentSummary } from '../api/types';
import type { ReadyAgent } from './loadAgent';
import type { ConversationState } from './model';
import type { V2AgentStreamFrame } from '@cma/client';
import { currentAgentSnapshot, currentAgentStatus } from './status';
import { currentExternalApproval } from './externalApproval';
import { isPendingTool } from './toolStatus';

export type ActivityStatus =
  'loading' | 'unknown' | 'working' | 'waiting_approval' | 'completed' | 'failed' | 'interrupted';

export interface ActivityRecheck {
  readonly through: number;
  readonly transcriptThrough?: number;
  readonly fragment?: { readonly turnId: string; readonly after: number };
}

export function confirmLiveActivity(
  recheck: ActivityRecheck | undefined,
  conversation: ConversationState,
  frame: V2AgentStreamFrame,
): ActivityRecheck | undefined {
  const turnId = conversation.activeRunId;
  if (
    recheck === undefined ||
    frame.type !== 'cma.agent.live' ||
    frame.data.delta === '' ||
    String(frame.data.turn_sequence) !== turnId ||
    frame.data.after_sequence !== conversation.cursor
  )
    return recheck;
  return { ...recheck, fragment: { turnId, after: frame.data.after_sequence } };
}

/** Display evidence only; resource status still owns command eligibility. */
export function projectActivity(state: ReadyAgent, summary?: AgentSummary, liveAvailable = true) {
  const { activityRecheck, conversation } = state;
  const freshFragment = activityRecheck?.fragment;
  const confirmed =
    activityRecheck === undefined ||
    (conversation.cursor >= (activityRecheck.transcriptThrough ?? activityRecheck.through) &&
      (conversation.cursor > activityRecheck.through ||
        (freshFragment?.turnId === conversation.activeRunId &&
          freshFragment?.after === conversation.cursor)));
  const loading = state.v2 !== undefined && (!liveAvailable || !confirmed);
  const cutoff = loading ? conversation.cursor : activityRecheck?.through;
  return {
    status: observedStatus(state, summary, loading),
    toolCalls:
      cutoff === undefined
        ? conversation.toolCalls
        : conversation.toolCalls.filter(
            (tool) => !isPendingTool(tool) || (tool.statusSequence ?? tool.sequence ?? 0) > cutoff,
          ),
  };
}

function observedStatus(
  state: ReadyAgent,
  summary: AgentSummary | undefined,
  loading: boolean,
): ActivityStatus | undefined {
  const { detail, conversation } = state;
  const status = currentAgentStatus(detail, conversation, summary);
  if (status !== 'ready' && status !== 'working' && status !== 'waiting_approval') return undefined;
  if (loading) return 'loading';
  if (state.v2 === undefined || conversation.agentCursor === undefined) {
    if (state.historyLoading) return 'loading';
    if (state.historyUnavailable) return 'unknown';
  }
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
