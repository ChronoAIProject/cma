import { useRef, useState } from 'react';
import type { ComposerSuggestionEditorHandle } from './ComposerSuggestionEditor';
import type { AgentController } from './controllerTypes';
import { answerTo, type Input, type MessageRequest } from './live';
import type { SuggestedReplySet } from './suggestions';
import { confirmSuggestionSend } from './suggestionMetrics';

function sameSet(left: SuggestedReplySet | undefined, right: SuggestedReplySet | undefined) {
  return (
    left !== undefined &&
    right !== undefined &&
    left.id === right.id &&
    left.viewerId === right.viewerId &&
    left.agentId === right.agentId &&
    left.answerId === right.answerId &&
    left.scope.turn_sequence === right.scope.turn_sequence &&
    left.scope.answer_sequence === right.scope.answer_sequence &&
    left.source.kind === right.source.kind &&
    left.source.version === right.source.version
  );
}

interface AsAnswer {
  readonly request: MessageRequest;
  /** Its text has left the message box, and what is written next is another message. */
  readonly saved: () => void;
  readonly accepted: (commandId: string) => void;
}

/** The suggestions for the last answer, and the one that the person changes in the message box. */
export function useSuggestionEditing(
  suggestions: SuggestedReplySet | undefined,
  input: Input,
  admissionAllowed: boolean,
) {
  const editorRef = useRef<ComposerSuggestionEditorHandle>(null);
  const [edited, setEdited] = useState<{ set: SuggestedReplySet; itemId: string }>();
  const [dismissed, setDismissed] = useState<SuggestedReplySet>();
  // The record forgets a message that has run or was put away, so the page remembers it.
  const consumed = suggestions !== undefined && isOver(input, suggestions);
  const source = consumed || sameSet(suggestions, dismissed) ? undefined : suggestions;
  if (consumed && !sameSet(suggestions, dismissed)) setDismissed(suggestions);
  if (edited && !sameSet(edited.set, source)) setEdited(undefined);
  const selection = edited && sameSet(edited.set, source) ? edited : undefined;
  return {
    source,
    contextualInput: selection !== undefined,
    admissionAllowed,
    inputAvailability(value: AgentController['inputAvailability']) {
      return selection && !admissionAllowed
        ? {
            ...value,
            allowed: false,
            notice: 'Suggested follow-ups are unavailable. Your draft is kept.',
          }
        : value;
    },
    editorRef,
    restore(text: string) {
      editorRef.current?.restore(text, () => setEdited(undefined));
    },
    edit(text: string) {
      const item = source?.items.find((candidate) => candidate.text === text);
      if (source && item)
        editorRef.current?.edit(text, (applied) =>
          setEdited(applied ? { set: source, itemId: item.id } : undefined),
        );
    },
    /** What a message says about the suggestion that it was before the person changed it. */
    asAnswer(): AsAnswer | undefined {
      if (!selection) return undefined;
      const { set, itemId } = selection;
      return {
        saved: () => setEdited(undefined),
        request: { kind: 'answer', answer: set.scope, written: true },
        accepted: (commandId) => confirmSuggestionSend(set, itemId, 'edited', commandId),
      };
    },
  };
}

/** One of them has arrived, or none can arrive any more. */
function isOver(input: Input, { scope }: SuggestedReplySet) {
  const delivery = answerTo(input, scope)?.delivery;
  return (
    delivery?.phase === 'accepted' ||
    delivery?.phase === 'ended' ||
    (delivery?.phase === 'refused' && delivery.closed === true)
  );
}
