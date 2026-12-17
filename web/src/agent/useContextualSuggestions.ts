import { useSuggestedReplyRead } from '../data/agentAuxiliary/suggestions';
import type { ConversationState } from './conversation';
import { useSuggestedReplies, type SuggestedReplySet } from './suggestions';

export function useContextualSuggestions(
  conversation: ConversationState | undefined,
  viewerId: string,
  agentId: string,
  enabled: boolean,
  provided?: SuggestedReplySet | null,
) {
  const answer = conversation?.messages.at(-1);
  const eligible =
    enabled &&
    answer?.finalAnswer &&
    !conversation?.activeRunId &&
    conversation?.latestTurnId === answer.runId;
  const result = useSuggestedReplyRead(
    agentId,
    viewerId,
    eligible && provided === undefined ? answer.runId : undefined,
    eligible && provided === undefined ? answer.sequence : undefined,
  );
  return useSuggestedReplies(
    conversation,
    viewerId,
    agentId,
    enabled ? (provided === undefined ? result : provided) : null,
  );
}
