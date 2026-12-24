import type { CmaWebClient } from '../../api/client';
import { createReadRuntime } from '../../data/readRuntime';
import { conversationFromTranscript } from '../conversation';
import type { AgentV2Session } from '../transport/client';
import { responsesConnection } from '../transport/responsesConnection';
import type { StreamFact } from './connection';
import { Following } from './following';

/** Keeps a stream of this session open and passes on what it reports. */
export function followed(
  session: AgentV2Session,
  signal: AbortSignal,
  report: (fact: StreamFact) => void,
): Promise<void> {
  const connection = responsesConnection({} as CmaWebClient, createReadRuntime(), session);
  const { agentId } = session.journal;
  const conversation = conversationFromTranscript({ agentId, turns: [], throughSeq: 0 });
  return new Following(connection, {
    conversation: () => conversation,
    report,
    changed: () => {},
    reconnected: () => {},
  }).run(signal);
}
