import type { ResolvedConfig } from '../config.js';
import { ProtocolError } from '../errors.js';
import {
  errorFromBody,
  readJsonBody,
  readText,
  requireSuccess,
  send,
  withDeadline,
  type OperationOptions,
} from '../http.js';
import { input, query, segment } from '../resources.js';
import { array, enumeration, nullable, text } from '../schema.js';
import { controlIdentifier, strict } from './controls-types.js';

function decimalOrder(value: unknown) {
  const order = text(value);
  if (!/^[1-9][0-9]{0,18}$/.test(order) || BigInt(order) > 9223372036854775807n)
    throw new ProtocolError('Invalid command review cursor');
  return order;
}

const page = strict({
  object: enumeration('cma.agent.command_reviews'),
  agent_id: controlIdentifier,
  data: array(
    strict({
      command_id: controlIdentifier,
      response_id: controlIdentifier,
      status: enumeration('in_progress', 'waiting_action'),
      delivery: enumeration(
        'dispatch_fenced',
        'write_confirmed',
        'execution_observed',
        'pre_write_failed',
        'recovery_required',
        'runtime_lost',
      ),
      review_required: (value: unknown) => {
        if (value !== true) throw new ProtocolError('Command review omitted the park indication');
        return value;
      },
    }),
  ),
  next_after: nullable(decimalOrder),
});

export function readCommandReviews(
  config: ResolvedConfig,
  agentId: string,
  options: OperationOptions & { readonly after?: string },
) {
  input(controlIdentifier, agentId);
  const { after } = options;
  if (after !== undefined) input(decimalOrder, after);
  const path = query(`/api/v2/agents/${segment(agentId)}/command-reviews`, { after });
  return withDeadline(config, options, async (signal, requestId) => {
    const { response, metadata } = await send(
      config,
      path,
      { ...options, cache: 'no-store' },
      signal,
      requestId,
    );
    if (response.status === 404 && after === undefined) {
      const body = await readText(response, signal);
      // The older router's unmatched route is an empty 404. Handler denials carry an error body.
      if (body === '' && response.headers.get('content-type') === null) return null;
      let parsed: unknown;
      try {
        parsed = JSON.parse(body);
      } catch {
        throw new ProtocolError('Command review lookup returned an invalid 404');
      }
      throw errorFromBody(response, parsed, metadata.requestId);
    }
    await requireSuccess(response, 200, signal, metadata.requestId);
    const result = page(await readJsonBody(response, signal, false));
    if (
      result.agent_id !== agentId ||
      result.data.length > 4 ||
      new Set(result.data.map((item) => item.command_id)).size !== result.data.length ||
      (result.next_after !== null &&
        after !== undefined &&
        BigInt(result.next_after) <= BigInt(after))
    )
      throw new ProtocolError('Command review page did not match the requested Agent or cursor');
    return result;
  });
}
