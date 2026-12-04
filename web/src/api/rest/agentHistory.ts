import type { Cma } from '@cma/client';
import type { CmaWebClient } from '../client';
import { exportRawHistory } from './history';
import { readOriginalRequest } from './originalRequest';
import { readReplyPreview } from './replyPreview';

export function agentHistoryClient(
  sdk: Cma,
): Pick<
  CmaWebClient,
  | 'readAgentEvents'
  | 'readRetainedOutput'
  | 'readAgentReplyPreview'
  | 'readAgentOriginalRequest'
  | 'readAgentTranscript'
  | 'exportAgentHistory'
> {
  return {
    readAgentEvents: async (id, options) => {
      const page = await sdk.agents.events(id, {
        after: options?.cursor,
        signal: options?.signal,
        ...(options?.cache === undefined ? {} : { cache: options.cache }),
        toolOutput: true,
        toolExitCodes: true,
      });
      return {
        items: page.items.map((event) => ({
          seq: event.seq,
          appendedAt: event.appended_at,
          retainedOutput: event.retained_output,
          kind: event.kind,
        })),
        next: page.next,
      };
    },
    readRetainedOutput: (id, options) => sdk.agents.retainedOutput(id, options),
    readAgentReplyPreview: (id, options) => readReplyPreview(sdk, id, options),
    readAgentOriginalRequest: (id, options) => readOriginalRequest(sdk, id, options),
    readAgentTranscript: async (id, options) => {
      const value = await sdk.agents.transcript(id, options);
      return {
        agentId: value.agent_id,
        throughSeq: value.through_seq,
        turns: value.turns.map((turn) => ({
          turnSequence: turn.turn_sequence,
          retainedOutput: turn.retained_output,
          startedAt: turn.started_at,
          ownerMessage: turn.owner_message,
          agentMessages: turn.agent_messages,
          messages: turn.messages.map((message) => ({
            sequence: message.sequence,
            ...(message.command_id === undefined ? {} : { commandId: message.command_id }),
            role: message.role,
            content: message.content,
            appendedAt: message.appended_at,
          })),
          outcome: turn.outcome,
        })),
      };
    },
    exportAgentHistory: (id, options) => exportRawHistory(sdk, id, options),
  };
}
