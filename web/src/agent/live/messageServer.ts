import type { Cma } from '@cma/client';
import type { InputMessage } from './input';
import type { InputServer } from './inputDelivery';

type Responses = Pick<Cma['responsesV2'], 'findAgentInputReceipt' | 'submitAgentInput'>;

/** The requests of a message that interrupts nothing. The same message gives the same body. */
export function messageServer(
  responses: Responses,
  agent: string,
): Required<Pick<InputServer, 'find' | 'submit'>> {
  return {
    async find(message) {
      const status = await responses.findAgentInputReceipt(agent, body(message), {
        idempotencyKey: message.id,
        timeoutMs: 5000,
      });
      return status?.receipt.command_id;
    },
    async submit(message) {
      const { commandId } = await responses.submitAgentInput(agent, body(message), {
        idempotencyKey: message.id,
      });
      return { commandId };
    },
  };
}

function body({ text, request }: InputMessage) {
  return {
    input: text,
    stream: true as const,
    ...(request?.kind === 'message' && request.afterTurn !== undefined
      ? { after_turn_sequence: request.afterTurn }
      : {}),
    ...(request?.kind === 'answer' ? { answer_context: request.answer } : {}),
  };
}
