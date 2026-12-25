import { useState } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { answerTo, type Input, type InputMessage } from './live';
import type { SuggestedReplySet } from './suggestions';
import { confirmSuggestionSend, useSuggestionExposure } from './suggestionMetrics';
import './SuggestedReplies.css';

export function SuggestedReplies({
  suggestions,
  input,
  disabled,
  onSend,
  onEdit,
}: {
  readonly onEdit?: (text: string) => void;
  readonly suggestions: SuggestedReplySet;
  readonly input: Input;
  readonly disabled: boolean;
  /** Tells whether the message was taken. Before that, the settings and the accounts are checked. */
  readonly onSend: (text: string, accepted: (commandId: string) => void) => Promise<boolean>;
}) {
  const [press, setPress] = useState<'preparing' | 'not-taken'>();
  const sent = answerTo(input, suggestions.scope);
  const phase = press === 'preparing' ? 'sending' : (sent?.delivery.phase ?? (press && 'refused'));
  const status = phase && sentText[phase];
  const choose = async (text: string, itemId: string) => {
    let taken = false;
    setPress('preparing');
    try {
      taken = await onSend(text, (commandId) =>
        confirmSuggestionSend(suggestions, itemId, 'original', commandId),
      );
    } finally {
      setPress(taken ? undefined : 'not-taken');
    }
  };
  // Only one that certainly did not arrive can be chosen again.
  const held = disabled || (sent !== undefined && sent.delivery.phase !== 'refused');
  const exposure = useSuggestionExposure(suggestions, !disabled);
  return (
    <section ref={exposure} className="suggested-replies" aria-label="Next you can ask">
      <span>Next you can ask</span>
      <span className="suggested-replies__source">
        {suggestions.source.kind === 'template' ? 'Scenario templates' : 'Suggested follow-ups'}
      </span>
      {status && (
        <AsyncStatus as="span" live="polite">
          {status}
        </AsyncStatus>
      )}
      {suggestions.items.map((item, index) => (
        <div className="suggested-replies__item" key={item.id}>
          <button type="button" disabled={held} onClick={() => void choose(item.text, item.id)}>
            {item.text}
          </button>
          {onEdit && (
            <button
              type="button"
              aria-label={`Edit suggestion ${index + 1} before sending`}
              onClick={() => onEdit(item.text)}
            >
              Edit before sending
            </button>
          )}
        </div>
      ))}
    </section>
  );
}

/** The message itself says more, and offers what can be done about it. */
const sentText: Partial<Record<InputMessage['delivery']['phase'], string>> = {
  sending: 'Sending suggestion…',
  checking: 'Sending suggestion…',
  unconfirmed: 'Awaiting confirmation.',
  unknown: 'Awaiting confirmation.',
  refused: 'Suggestion not sent. Try again.',
};
