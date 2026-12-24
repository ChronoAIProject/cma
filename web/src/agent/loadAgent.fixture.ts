import type { CmaWebClient } from '../api/client';
import { createReadRuntime } from '../data/readRuntime';
import { conversationFromTranscript } from './conversation';
import type { AgentLoadLineage, ReadyAgent } from './loadAgent';
import { connect } from './transport/connect';

/** Connects and loads as `LiveAgent` does, and returns what it would hold at the end. */
export async function loadAgent(
  client: CmaWebClient,
  agentId: string,
  signal: AbortSignal,
  allowIncomplete = false,
  place?: AgentLoadLineage,
  onPart?: (ready: ReadyAgent) => void,
): Promise<ReadyAgent> {
  const { connection } = await connect(client, createReadRuntime(), agentId, signal, { place });
  let ready: ReadyAgent | undefined;
  await connection.load(
    { signal, place, parts: allowIncomplete || onPart !== undefined, anew: true },
    ({ details, change, history, items }) => {
      const blank = conversationFromTranscript({ agentId, turns: [], throughSeq: 0 });
      ready = {
        ...details,
        conversation: change(ready?.conversation ?? blank, 'loading'),
        v2: connection.session,
        v2Items: items,
        historyLoading: history === 'loading',
        historyUnavailable: history === 'unavailable',
      };
      if (history === 'loading') onPart?.(ready);
    },
  );
  return ready!;
}
