import type { ResolvedConfig, ResponseMetadata } from '../config.js';
import type { OperationOptions, RequestOptions } from '../http.js';
import { ApiError, ProtocolError } from '../errors.js';
import {
  array,
  enumeration,
  nullable,
  object,
  positiveInteger,
  text,
  type Output,
  type Parser,
} from '../schema.js';
import { input, query, read, segment, type EventOptions } from '../resources.js';

export const messageId = (value: unknown) => {
  const parsed = text(value);
  if (!/^event:[1-9]\d*$/.test(parsed) || !Number.isSafeInteger(Number(parsed.slice(6))))
    throw new ProtocolError('expected an event:<positive sequence> message ID');
  return parsed;
};
const vote = enumeration('up', 'down');
const feedback = object({ message_id: messageId, vote: nullable(vote) });
const feedbackPage = object({
  items: array(object({ message_id: messageId, vote })),
  next: nullable(positiveInteger),
});
export type MessageVote = Output<typeof vote>;
export type MessageFeedback = Output<typeof feedback>;
export type MessageFeedbackPage = Output<typeof feedbackPage>;

// Older services and intermediaries can refuse feedback without a problem document.
export async function readFeedback<Value>(
  config: ResolvedConfig,
  path: string,
  parse: Parser<Value>,
  options: RequestOptions,
): Promise<Value> {
  let received: ResponseMetadata | undefined;
  try {
    return await read(
      {
        ...config,
        responseObserver: async (metadata) => {
          received = metadata;
          await config.responseObserver?.(metadata);
        },
      },
      path,
      parse,
      { ...options, cache: 'no-store' },
    );
  } catch (cause) {
    if (
      cause instanceof ProtocolError &&
      received &&
      ([401, 403, 404, 409, 429].includes(received.status) || received.status >= 500)
    )
      throw new ApiError(
        received.status,
        'Feedback request refused.',
        undefined,
        received.requestId,
      );
    throw cause;
  }
}

export function listMessageFeedback(config: ResolvedConfig, id: string, options: EventOptions) {
  return readFeedback(
    config,
    query(`/api/v1/agents/${segment(id)}/message-feedback`, {
      after: options.after,
      limit: options.limit,
    }),
    (raw) => {
      const page = feedbackPage(raw);
      if (page.items.length > 200 || (page.next !== null && page.next <= (options.after ?? 0)))
        throw new ProtocolError('Agent Manager returned invalid message feedback.');
      return page;
    },
    options,
  );
}
export function setMessageFeedback(
  config: ResolvedConfig,
  id: string,
  message: string,
  value: MessageVote | null,
  options: OperationOptions,
) {
  const expected = input(messageId, message);
  return readFeedback(
    config,
    `/api/v1/agents/${segment(id)}/messages/${expected}/feedback`,
    (raw) => {
      const parsed = feedback(raw);
      if (parsed.message_id !== expected || parsed.vote !== value)
        throw new ProtocolError('Agent Manager returned different message feedback.');
      return parsed;
    },
    {
      ...options,
      method: 'PUT',
      body: input(object({ vote: nullable(vote) }), { vote: value }),
      expectedStatus: 200,
    },
  );
}
