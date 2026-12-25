import type { CmaWebClient } from '../../api/client';
import type { AgentLiveEvent } from '../../api/types';
import type { Connection, History, LoadedPart, StreamFact } from '../live/connection';
import type { ReadyAgent } from '../loadAgent';
import { HydrationEvents, type StreamPosition } from '../mergeHydration';
import type { ConversationState } from '../model';
import { refreshConversation } from '../refreshConversation';
import type { AgentV2Session } from './client';
import { loadAguiAgent } from './loadAgui';
import { discardOpeningReads } from './openingReads';
import { readAgentDetails } from './projections';

/** The older protocol of a tab that has kept it. The answer to a message carries its events. */
export function aguiConnection(
  client: CmaWebClient,
  agentId: string,
  account?: Pick<AgentV2Session, 'authorizeLoad'>,
): Connection {
  const hydration = new HydrationEvents();
  /** The reader whose events of an unfinished entry are already shown. */
  let writer: StreamPosition | undefined;
  /**
   * One recorded entry consists of several events, and only the last one carries its position. One
   * reader shows them as they come. Another one beside it keeps them until it knows the position.
   */
  const events = (from: ConversationState, report: (fact: StreamFact) => void) => {
    const position: StreamPosition = { cursor: from.cursor };
    let waiting: AgentLiveEvent[] = [];
    return (event: AgentLiveEvent) =>
      report({
        type: 'event',
        change(current, held) {
          const apply = (state: ConversationState, part: AgentLiveEvent) =>
            hydration.apply(state, part, agentId, held !== 'complete', position);
          const { cursor } = event;
          // Unrecorded pieces stand alone, and so does the start of an answer, without a position.
          if (event['cma:live'] === true || (cursor === undefined && event.type === 'RUN_STARTED'))
            return apply(current, event);
          if (cursor === undefined) {
            const mayBeKnown = position.cursor < current.cursor;
            if (waiting.length || mayBeKnown || (writer && writer !== position)) {
              waiting.push(event);
              return current;
            }
            writer = position;
            return apply(current, event);
          }
          const entry = [...waiting, event];
          waiting = [];
          // Another reader was faster. Its entry is the same one.
          if (cursor <= current.cursor) {
            position.cursor = Math.max(position.cursor, cursor);
            return current;
          }
          writer = undefined;
          return entry.reduce(apply, current);
        },
      });
  };
  return {
    answer: events,
    async load({ signal, place, anew, onChecked }, show) {
      discardOpeningReads(client, agentId);
      if (anew) hydration.reset();
      await account?.authorizeLoad(signal);
      onChecked?.();
      const part = (
        ready: ReadyAgent & Partial<Awaited<ReturnType<typeof loadAguiAgent>>>,
        history: History,
      ): LoadedPart => ({
        details: { detail: ready.detail, workspace: ready.workspace },
        history,
        failure: ready.historyFailure,
        change:
          history === 'loading' && isBlank(ready)
            ? undefined
            : (current, held) =>
                held === 'complete'
                  ? refreshConversation(current, { durableEvents: [], ...ready })
                  : hydration.merge(ready.conversation, agentId, history === 'complete'),
      });
      const ready = await loadAguiAgent(
        client,
        agentId,
        signal,
        anew,
        place && { agentId, ...place },
        anew ? (partial) => show(part(partial, 'loading')) : undefined,
      );
      show(part(ready, ready.historyUnavailable ? 'unavailable' : 'complete'));
    },
    readDetails(place, signal) {
      discardOpeningReads(client, agentId);
      return readAgentDetails(client, agentId, place, signal);
    },
    async readDetail(signal) {
      const detail = await client.readAgent(agentId, { signal });
      signal.throwIfAborted();
      return detail;
    },
    // An Agent without any event has no position either, but then its history is complete.
    canFollow: ({ cursor }, history) => cursor > 0 || history === 'complete',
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
          if (!signal.aborted) onEvent(event);
        },
      });
    },
  };
}

function isBlank({ conversation }: ReadyAgent) {
  return conversation.cursor === 0 && conversation.messages.length === 0;
}
