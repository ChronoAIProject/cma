import type { CmaWebClient } from '../../api/client';
import type { AgentLiveEvent } from '../../api/types';
import { legacyAgentInput } from '../legacyAgentInput';
import type { MessageRequests, OpenConversation } from '../live/connection';
import { isOrdinary, MessageNotStartedError, type OrdinaryMessage } from '../live/inputDelivery';
import { changeServer, interruption, messageServer } from '../live/messageServer';
import type { AgentV2Session } from './client';

const QUESTION_MS = 5000;

/** The newer protocol. It names the command of every message and can be asked about it. */
export function responsesMessages(session: AgentV2Session): MessageRequests {
  const { responses } = session;
  const { agentId } = session.journal;
  return {
    ...messageServer(responses, agentId, () => session.authorizeInput()),
    ...changeServer(responses, agentId),
    interruption: (target) => interruption(responses, agentId, target),
    questions: {
      check: () => session.authorize(),
      status: (commandId) => responses.readCommand(commandId, { timeoutMs: QUESTION_MS }),
    },
  };
}

/**
 * The older protocol. It knows a message by its key and names the turn that the message has
 * started. The answer to a message carries the events of that turn.
 */
export function aguiMessages(
  client: Pick<CmaWebClient, 'runAgent'>,
  session: Pick<AgentV2Session, 'findOlderInput' | 'journal'>,
  { answer, signal }: OpenConversation,
): MessageRequests {
  const { agentId } = session.journal;
  const body = ({ id, text, request }: OrdinaryMessage) =>
    legacyAgentInput(agentId, id, text, request.kind === 'answer' ? request.answer : undefined);
  return {
    async find(message) {
      const options = { idempotencyKey: message.id, timeoutMs: QUESTION_MS };
      const receipt = await session.findOlderInput(body(message), options);
      if (receipt?.runId === null) throw new MessageNotStartedError();
      return receipt?.runId;
    },
    async submit(message) {
      if (!isOrdinary(message)) throw new Error('This page cannot send such a message.');
      const reading = answer();
      const stream = new AbortController();
      return new Promise((resolve, reject) => {
        let accepted = false;
        const onEvent = (event: AgentLiveEvent) => {
          if (event.threadId !== agentId) return;
          // An error alone does not say whether the server has the message.
          if (!accepted && event.type !== 'RUN_ERROR') {
            accepted = true;
            // From now on nobody has to wait, and a page that is closed needs no events.
            const end = () => stream.abort();
            if (signal.aborted) end();
            else signal.addEventListener('abort', end, { signal: stream.signal });
            resolve({ commandId: event.runId });
          }
          if (!stream.signal.aborted) reading?.read(event);
        };
        client
          .runAgent(body(message), {
            idempotencyKey: message.id,
            signal: stream.signal,
            onEvent,
          })
          .then(() => reject(new Error('The server did not say whether it took the message.')))
          // What gets lost after the start comes with the stream of the conversation.
          .catch(reject)
          .finally(() => {
            stream.abort();
            reading?.end();
          });
      });
    },
  };
}
