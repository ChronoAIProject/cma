import type { CmaWebClient } from '../../api/client';
import type { AgentLiveEvent } from '../../api/types';
import type { Connection, History, LoadedPart, StreamFact } from '../live/connection';
import type { ReadyAgent } from '../loadAgent';
import { HydrationEvents, type StreamPosition } from '../mergeHydration';
import type { ConversationState } from '../model';
import { refreshConversation } from '../reopenAgent';
import { loadAguiAgent } from './loadAgui';
import { readAgentDetails } from './projections';

/** The older protocol of a tab that has kept it. The answer to a message carries its events. */
export function aguiConnection(client: CmaWebClient, agentId: string): Connection {
  const hydration = new HydrationEvents();
  /** One recorded entry consists of several events, and only the last one carries its position. */
  const events = (from: ConversationState, report: (fact: StreamFact) => void) => {
    const position: StreamPosition = { cursor: from.cursor };
    let entry: AgentLiveEvent[] = [];
    return (event: AgentLiveEvent) => {
      // Unrecorded pieces stand alone, and so does the start of an answer, which has no position.
      const alone =
        event['cma:live'] === true || (event.cursor === undefined && event.type === 'RUN_STARTED');
      const parts = alone ? [event] : [...entry, event];
      if (!alone) {
        entry = event.cursor === undefined ? parts : [];
        if (event.cursor === undefined) return;
      }
      report({
        type: 'event',
        change(current, held) {
          // Another stream was faster. Its entry is the same one.
          if (event.cursor !== undefined && event.cursor <= current.cursor) {
            position.cursor = Math.max(position.cursor, event.cursor);
            return current;
          }
          return parts.reduce(
            (state, part) => hydration.apply(state, part, agentId, held !== 'complete', position),
            current,
          );
        },
      });
    };
  };
  return {
    answer: events,
    async load({ signal, place, parts, onChecked }, show) {
      if (parts) hydration.reset();
      onChecked?.();
      const part = (
        ready: ReadyAgent & Partial<Awaited<ReturnType<typeof loadAguiAgent>>>,
        history: History,
      ): LoadedPart => ({
        details: { detail: ready.detail, workspace: ready.workspace },
        history,
        streamable: ready.replayReady === true,
        change(current, held) {
          if (held === 'complete')
            return refreshConversation(current, { durableEvents: [], ...ready });
          const { conversation } = ready;
          if (history === 'loading' && conversation.cursor === 0 && !conversation.messages.length)
            return current;
          return hydration.merge(conversation, agentId, history === 'complete');
        },
      });
      const ready = await loadAguiAgent(
        client,
        agentId,
        signal,
        parts,
        place && { agentId, ...place },
        parts ? (partial) => show(part(partial, 'loading')) : undefined,
      );
      show(part(ready, ready.historyUnavailable ? 'unavailable' : 'complete'));
    },
    readDetails: (place, signal) => readAgentDetails(client, agentId, place, signal),
    async readDetail(signal) {
      const detail = await client.readAgent(agentId, { signal });
      signal.throwIfAborted();
      return detail;
    },
    follow({ signal, from, once }, report) {
      const onEvent = events(from, report);
      // The client reports even the ordinary end of a followed stream as a failed read.
      return client.replayAgent(agentId, {
        signal,
        after: from.cursor,
        follow: !once,
        maxReconnects: 0,
        onAccepted() {
          signal.throwIfAborted();
          report({ type: 'accepted' });
        },
        onEvent(event) {
          signal.throwIfAborted();
          onEvent(event);
        },
      });
    },
  };
}
