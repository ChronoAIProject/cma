import { mergeTranscriptSnapshot } from './chronology';
import { foldAgentEvent, type ConversationState } from './conversation';
import { foldV2Item } from './transport/projection';
import { noReviews, withApprovalProjection } from './transport/externalApprovalProjection';
import type { AgentEvent } from '../api/types';
import type { ReadyAgent } from './loadAgent';

/** Completes the held conversation with a load that was read while its stream went on. */
export function refreshConversation(
  current: ConversationState,
  next: Pick<ReadyAgent, 'conversation' | 'v2Items'> & {
    readonly durableEvents: readonly AgentEvent[];
  },
): ConversationState {
  if (next.v2Items !== undefined) {
    if (current.agentIncarnation !== next.conversation.agentIncarnation)
      throw new Error('Agent snapshot changed conversation identity.');
    // Policy belongs to the freshly qualified read, even when its durable cursor
    // is unchanged. Preserve newer live/terminal state while replacing authority.
    const baseline = withApprovalProjection(
      current,
      next.conversation.externalApprovalProjection ?? noReviews,
    );
    return next.v2Items.reduce(foldV2Item, baseline);
  }
  if (current.cursor > next.conversation.cursor) return current;
  const folded = next.durableEvents.reduce(foldAgentEvent, current);
  return {
    ...mergeTranscriptSnapshot(folded, next.conversation, current.cursor),
    usage:
      (next.conversation.usage?.throughSeq ?? 0) >= (folded.usage?.throughSeq ?? 0)
        ? next.conversation.usage
        : folded.usage,
  };
}
