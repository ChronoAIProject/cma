import type { ResolvedConfig } from '../config.js';
import { ProtocolError } from '../errors.js';
import { input, read, segment, type DispatchOptions } from '../resources.js';
import { positiveInteger, type Output } from '../schema.js';
import { controlIdentifier, strict } from './controls-types.js';
import { controlKeyHeaders } from './controls.js';
import { interruption, requireInterruptionTarget } from './interruption.js';

export const v2SendNowRequest = strict({
  source_command_id: controlIdentifier,
  expected_command_revision: positiveInteger,
  active_response_id: controlIdentifier,
  turn_sequence: positiveInteger,
  expected_agent_revision: positiveInteger,
});
export type V2SendNowRequest = Output<typeof v2SendNowRequest>;

export async function sendNow(
  config: ResolvedConfig,
  agent: string,
  queuedResponse: string,
  body: V2SendNowRequest,
  options: DispatchOptions,
) {
  input(controlIdentifier, agent);
  input(controlIdentifier, queuedResponse);
  const intent = v2SendNowRequest(input(v2SendNowRequest, body));
  if (queuedResponse === intent.active_response_id)
    throw new ProtocolError('Send now requires a distinct queued response');
  const result = await read(
    config,
    `/api/v2/agents/${segment(agent)}/responses/${segment(queuedResponse)}/send-now`,
    interruption,
    {
      ...options,
      method: 'POST',
      body: intent,
      headers: controlKeyHeaders(options?.idempotencyKey),
      expectedStatus: 202,
    },
  );
  requireInterruptionTarget(result, agent, intent.active_response_id, intent);
  if (
    result.response.receipt.response_id === queuedResponse ||
    result.response.receipt.command_id === intent.source_command_id ||
    result.control.receipt.command_id === intent.source_command_id
  )
    throw new ProtocolError('Send now receipt did not identify a distinct successor');
  return result;
}
