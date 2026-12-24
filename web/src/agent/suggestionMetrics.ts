import { subscribeToPageFocus } from '../data/pageFocus';
import { useEffect, useRef } from 'react';
import type { ConversationState } from './conversation';
import type { SuggestedReplySet } from './suggestions';

export type SuggestionSendMode = 'original' | 'edited';
type Scope = {
  viewerId: string;
  agentId: string;
  setId: string;
  answerId: string;
  strategyVersion: string;
};
export type SuggestionMetric = Scope &
  (
    | { kind: 'exposure' }
    | {
        kind: 'send_confirmed';
        itemId: string;
        mode: SuggestionSendMode;
        /** On the older protocol the turn that the message has started. */
        commandId: string;
      }
    | {
        kind: 'task_outcome';
        itemId: string;
        mode: SuggestionSendMode;
        /** On the older protocol the turn that the message has started. */
        commandId: string;
        outcome: 'completed' | 'failed' | 'interrupted';
      }
  );
const pending = new Map<
  string,
  { metric: Extract<SuggestionMetric, { kind: 'send_confirmed' }>; at: number }
>();
const emitted = new Map<string, number>();
const limit = 100;
const lifetime = 30 * 60 * 1000;

function scope(set: SuggestedReplySet): Scope {
  return {
    viewerId: set.viewerId,
    agentId: set.agentId,
    setId: set.id,
    answerId: set.answerId,
    strategyVersion: set.source.version,
  };
}

function emit(key: string, metric: SuggestionMetric) {
  const now = Date.now();
  for (const [identity, at] of emitted) if (now - at > lifetime) emitted.delete(identity);
  if (emitted.has(key)) return false;
  emitted.set(key, now);
  if (emitted.size > limit) emitted.delete(emitted.keys().next().value!);
  window.dispatchEvent(
    new CustomEvent<SuggestionMetric>('cma:suggestion-metric', { detail: metric }),
  );
  return true;
}

export function confirmSuggestionSend(
  set: SuggestedReplySet,
  itemId: string,
  mode: SuggestionSendMode,
  commandId: string,
) {
  if (!set.items.some((item) => item.id === itemId)) return;
  const key = JSON.stringify([set.viewerId, set.agentId, set.id, itemId, commandId]);
  const metric = { ...scope(set), kind: 'send_confirmed' as const, itemId, mode, commandId };
  if (!emit(`send:${key}`, metric)) return;
  pending.set(key, { metric, at: Date.now() });
  if (pending.size > limit) pending.delete(pending.keys().next().value!);
}

export function useSuggestionExposure(set: SuggestedReplySet, enabled: boolean) {
  const element = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!enabled || !element.current || typeof IntersectionObserver === 'undefined') return;
    let intersecting = false;
    const expose = () => {
      if (document.visibilityState !== 'visible' || !intersecting) return;
      emit(`exposure:${JSON.stringify([set.viewerId, set.agentId, set.id])}`, {
        ...scope(set),
        kind: 'exposure',
      });
    };
    const observer = new IntersectionObserver(
      (entries) => {
        intersecting = entries.some(
          (entry) => entry.isIntersecting && entry.intersectionRatio >= 0.5,
        );
        expose();
      },
      { threshold: 0.5 },
    );
    observer.observe(element.current);
    const unsubscribe = subscribeToPageFocus(expose);
    return () => {
      observer.disconnect();
      unsubscribe();
    };
  }, [set, enabled]);
  return element;
}

export function useSuggestionOutcomes(
  conversation: ConversationState | undefined,
  viewerId: string,
  agentId: string,
) {
  useEffect(() => {
    for (const [key, entry] of pending) {
      if (Date.now() - entry.at > lifetime) {
        pending.delete(key);
        continue;
      }
      const { metric } = entry;
      if (!conversation || metric.viewerId !== viewerId || metric.agentId !== agentId) continue;
      const { commandId } = metric;
      const { messages, responseBinding } = conversation;
      const turn =
        messages.find((message) => message.commandId === commandId)?.runId ??
        (responseBinding?.commandId === commandId
          ? String(responseBinding.turnSequence)
          : commandId);
      const outcome = conversation.turnOutcomes?.[turn];
      if (!outcome) continue;
      emit(`outcome:${key}`, { ...metric, kind: 'task_outcome', outcome });
      pending.delete(key);
    }
  }, [conversation, viewerId, agentId]);
}
