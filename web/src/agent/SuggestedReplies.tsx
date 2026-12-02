import { AsyncStatus } from '../ui/AsyncStatus';
import { useLayoutEffect, useRef, useState } from 'react';
import type { SuggestedReplySet } from './suggestions';
import type { AgentController } from './controller';
import type { MessageAcceptance } from './controllerTypes';
import {
  confirmSuggestionSend,
  rememberSuggestionRequest,
  useSuggestionExposure,
} from './suggestionMetrics';
import './SuggestedReplies.css';

export function SuggestedReplies({
  suggestions,
  controller,
  disabled,
  onSend,
  onEdit,
}: {
  readonly onEdit?: (text: string) => void;
  readonly suggestions: SuggestedReplySet;
  readonly controller: AgentController;
  readonly disabled: boolean;
  readonly onSend: (
    text: string,
    accepted: (receipt?: MessageAcceptance) => void,
    refused: (reason?: 'answer_changed' | 'suggestions_unavailable') => void,
  ) => void | Promise<void>;
}) {
  const active = useRef(true);
  const locked = useRef(false);
  const [state, setState] = useState<
    'ready' | 'sending' | 'unconfirmed' | 'accepted' | 'failed' | 'expired'
  >('ready');
  const [requestKey, setRequestKey] = useState<string>();
  useLayoutEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, []);
  const retained = controller.readSuggestionRequest?.();
  const scopedRequest =
    retained?.answerContext?.turn_sequence === suggestions.scope.turn_sequence &&
    retained?.answerContext?.answer_sequence === suggestions.scope.answer_sequence;
  const visible =
    state !== 'accepted' &&
    state !== 'expired' &&
    !(scopedRequest && retained.state === 'accepted');
  const exposure = useSuggestionExposure(suggestions, visible && !disabled);
  useLayoutEffect(() => {
    if (!scopedRequest || retained.state !== 'accepted') return;
    const item = suggestions.items.find((candidate) => candidate.text === retained.input);
    if (item)
      confirmSuggestionSend(suggestions, item.id, 'original', retained.receipt ?? undefined);
  }, [retained, scopedRequest, suggestions]);
  const effectiveState =
    state === 'unconfirmed' && requestKey !== undefined && !retained ? 'failed' : state;
  const status =
    effectiveState === 'sending'
      ? 'Sending suggestion…'
      : effectiveState === 'unconfirmed' || (scopedRequest && retained.state === 'pending')
        ? 'Awaiting confirmation — recover the pending request.'
        : effectiveState === 'failed'
          ? 'Suggestion not sent. Try again.'
          : undefined;
  if (
    state === 'accepted' ||
    state === 'expired' ||
    (scopedRequest && retained.state === 'accepted')
  )
    return null;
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
          <button
            type="button"
            disabled={
              disabled ||
              (scopedRequest && retained.state === 'pending') ||
              (effectiveState !== 'ready' && effectiveState !== 'failed')
            }
            onClick={() => {
              if (
                (locked.current && effectiveState !== 'failed') ||
                disabled ||
                (scopedRequest && retained.state === 'pending')
              )
                return;
              locked.current = true;
              setState('sending');
              void Promise.resolve(
                onSend(
                  item.text,
                  (receipt) => {
                    confirmSuggestionSend(suggestions, item.id, 'original', receipt);
                    if (active.current) setState('accepted');
                  },
                  (reason) => {
                    if (!active.current) return;
                    locked.current = false;
                    setState(reason === undefined ? 'failed' : 'expired');
                  },
                ),
              ).then(() => {
                if (!active.current) return;
                const input = controller.readSuggestionRequest?.();
                if (
                  input?.input === item.text &&
                  input.answerContext?.answer_sequence === suggestions.scope.answer_sequence &&
                  input.answerContext?.turn_sequence === suggestions.scope.turn_sequence
                ) {
                  if (input.state === 'pending')
                    rememberSuggestionRequest(suggestions, item.id, 'original', input.key);
                  else
                    confirmSuggestionSend(
                      suggestions,
                      item.id,
                      'original',
                      input.receipt ?? undefined,
                    );
                }
                setRequestKey(input?.key);
                setState((current) =>
                  current === 'accepted' || current === 'expired' || current === 'failed'
                    ? current
                    : 'unconfirmed',
                );
              });
            }}
          >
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
