import type { Input } from './live';
import type { ConversationState } from './conversation';
import type { SuggestedReplySet } from './suggestions';
import { useContextualSuggestions } from './useContextualSuggestions';
import { useSuggestionEditing } from './useSuggestionEditing';
import { useSuggestionOutcomes } from './suggestionMetrics';
import { useCmaClient } from '../api/context';
import { useTaskExperience } from '../taskExperience';

export function useAgentSuggestions({
  conversation,
  viewerId,
  agentId,
  enabled,
  input,
  provided,
}: {
  conversation: ConversationState | undefined;
  viewerId: string;
  agentId: string;
  enabled: boolean;
  input: Input;
  provided?: SuggestedReplySet | null;
}) {
  const policy = useTaskExperience(useCmaClient(), viewerId);
  const nextIsKnown = input.messages.some(
    ({ delivery }) => delivery.phase === 'accepted' && !delivery.started,
  );
  const selected = useContextualSuggestions(
    conversation,
    viewerId,
    agentId,
    enabled && !nextIsKnown,
    provided,
  );
  useSuggestionOutcomes(conversation, viewerId, agentId);
  return useSuggestionEditing(selected, input, policy.suggested_followup_admission);
}
