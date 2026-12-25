import { ApiError, type Cma } from '@cma/client';
import { isIdentityChanged } from '../transport/identity';
import type {
  AdmittedInput,
  InterruptRequest,
  MessageRequest,
  OrdinaryRequest,
  OwnMessage,
} from './input';
import type { ChangeServer } from './changeDelivery';
import { FollowingRequestNotSentError, type InputServer } from './inputDelivery';

type Responses = Pick<
  Cma['responsesV2'],
  'findAgentInputReceipt' | 'submitAgentInput' | 'observeControls' | 'interruptWithInput'
>;

const QUESTION_MS = 5000;

/**
 * The requests of a message in the newer protocol. The same message gives the same body. `check`
 * asks who is signed in, because a press can need a second request.
 */
export function messageServer(
  responses: Responses,
  agent: string,
  check: () => Promise<void>,
): Required<Pick<InputServer, 'find' | 'submit'>> {
  type Sent = Pick<OwnMessage, 'id' | 'text'>;
  const send = async ({ id, text }: Sent, request: OrdinaryRequest): Promise<AdmittedInput> => {
    const options = { idempotencyKey: id };
    const { commandId } = await responses.submitAgentInput(agent, body(text, request), options);
    return { commandId };
  };
  const interrupt = async (
    { id, text }: Sent,
    { responseId, turn, revision }: InterruptRequest,
  ): Promise<AdmittedInput> => {
    const { control, response } = await responses.interruptWithInput(
      agent,
      responseId,
      { turn_sequence: turn, expected_agent_revision: revision, text },
      { idempotencyKey: id },
    );
    return { commandId: response.receipt.command_id, controlId: control.receipt.command_id };
  };
  /** The Agent went on after its revision was read. If nobody can say how, nothing goes out. */
  const following = async (refused: InterruptRequest) => {
    try {
      const request = await interruption(responses, agent, refused);
      await check();
      return request;
    } catch (error) {
      throw isIdentityChanged(error) ? error : new FollowingRequestNotSentError(error);
    }
  };
  return {
    async find({ id, text, request }) {
      const options = { idempotencyKey: id, timeoutMs: QUESTION_MS };
      const status = await responses.findAgentInputReceipt(agent, body(text, request), options);
      return status?.receipt.command_id;
    },
    async submit(message, rekeyed) {
      const { text, request } = message;
      // Its record has no position, so `repeatable` never lets it come here.
      if (request.kind === 'steer') throw new Error('This page cannot repeat such a message.');
      if (request.kind !== 'interrupt') return send(message, request);
      try {
        return await interrupt(message, request);
      } catch (error) {
        if (!(error instanceof ApiError) || error.code !== 'response_interrupt_not_admitted')
          throw error;
      }
      const next = await following(request);
      const sent = { id: await rekeyed(next), text };
      return next.kind === 'interrupt' ? interrupt(sent, next) : send(sent, next);
    },
  };
}

/** The requests of an edit or a removal. */
export const changeServer = (
  responses: Pick<Cma['responsesV2'], 'editQueuedInput' | 'cancelQueuedResponse'>,
  agent: string,
): Pick<ChangeServer, 'change'> => ({
  async change({ key, commandId, responseId, revision, text }) {
    const source = { source_command_id: commandId, expected_command_revision: revision };
    const options = { idempotencyKey: key };
    if (text === undefined) {
      await responses.cancelQueuedResponse(agent, responseId, source, options);
      return undefined;
    }
    const body = { ...source, text };
    const edited = await responses.editQueuedInput(agent, responseId, body, options);
    return edited.command_revision;
  },
});

/**
 * What a message has to ask for now to stop this response. If the response has ended, there is
 * nothing to stop, and it is an ordinary message right after that turn.
 */
export async function interruption(
  responses: Pick<Responses, 'observeControls'>,
  agent: string,
  { responseId, turn }: Pick<InterruptRequest, 'responseId' | 'turn'>,
): Promise<Exclude<MessageRequest, { kind: 'answer' | 'steer' }>> {
  const now = await responses.observeControls(agent, responseId, { timeoutMs: QUESTION_MS });
  if (now.target?.turn_sequence !== turn)
    throw new Error('The response changed. Check the conversation, then send your message again.');
  if (!now.target_active) return { kind: 'message', afterTurn: turn };
  if (!now.runtime_support.cancel)
    throw new Error(
      'This Agent can’t interrupt the current task. You can queue your message instead.',
    );
  return { kind: 'interrupt', responseId, turn, revision: now.agent_revision };
}

function body(text: string, request: OrdinaryRequest) {
  return {
    input: text,
    stream: true as const,
    ...(request.kind === 'answer' ? { answer_context: request.answer } : {}),
    ...(request.kind === 'message' && request.afterTurn !== undefined
      ? { after_turn_sequence: request.afterTurn }
      : {}),
  };
}
