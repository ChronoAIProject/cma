import type { ResolvedConfig } from '../config.js';
import { ApiError, ProtocolError, ValidationError } from '../errors.js';
import {
  errorFromBody,
  readJsonBody,
  readText,
  requireSuccess,
  send,
  withDeadline,
  type OperationOptions,
} from '../http.js';
import { input, read, segment, type CommandOptions, type DispatchOptions } from '../resources.js';
import {
  controlIdentifier,
  v2CommandStatus,
  v2ControlReceiptObservation,
  v2ControlReceiptRequest,
  v2ControlRequest,
  v2ResponseControl,
  v2ResponseControls,
  type V2ControlReceiptRequest,
  type V2ResponseControl,
  type V2ResponseControlRequest,
} from './controls-types.js';

function path(agent: string, response: string) {
  input(controlIdentifier, agent);
  input(controlIdentifier, response);
  return `/api/v2/agents/${segment(agent)}/responses/${segment(response)}/controls`;
}
export async function observeControls(
  config: ResolvedConfig,
  agent: string,
  response: string,
  options: OperationOptions,
) {
  const result = await read(config, path(agent, response), v2ResponseControls, {
    ...options,
    cache: 'no-store',
    headers: { Prefer: 'cma-send-now' },
  });
  if (
    result.response.receipt.agent_id !== agent ||
    result.response.receipt.response_id !== response
  )
    throw new ProtocolError('response control observation identity did not match the request');
  return result;
}
export async function submitControl(
  config: ResolvedConfig,
  agent: string,
  response: string,
  body: V2ResponseControlRequest,
  options: DispatchOptions,
) {
  const route = path(agent, response);
  // Parse to a new object before credential/network IO: caller mutation must
  // not change either the sent body or the receipt comparison after awaiting.
  const intent = v2ControlRequest(input(v2ControlRequest, body));
  const result = await read(config, route, v2ResponseControl, {
    ...options,
    method: 'POST',
    body: intent,
    headers: controlKeyHeaders(options?.idempotencyKey),
    expectedStatus: 202,
  });
  requireOriginalTarget(result, agent, response, intent);
  return result;
}

export async function lookupControlReceipt(
  config: ResolvedConfig,
  agent: string,
  response: string,
  body: V2ControlReceiptRequest,
  options: CommandOptions,
) {
  const route = `${path(agent, response)}/lookup`;
  const intent = v2ControlReceiptRequest(input(v2ControlReceiptRequest, body));
  const request = {
    ...options,
    method: 'POST',
    body: intent,
    headers: controlKeyHeaders(options?.idempotencyKey),
    cache: 'no-store' as const,
  };
  const result = await withDeadline(config, options, async (signal, requestId) => {
    const { response: reply, metadata } = await send(config, route, request, signal, requestId);
    // Older routers return an empty 404 for the absent lookup route.
    if (reply.status === 404 && !reply.headers.has('content-type')) {
      const text = await readText(reply, signal);
      if (text === '')
        throw new ApiError(
          404,
          'The control receipt lookup is unavailable.',
          undefined,
          metadata.requestId,
        );
      let problem: unknown;
      try {
        problem = JSON.parse(text);
      } catch {
        throw new ProtocolError('Control receipt lookup returned an invalid 404');
      }
      throw errorFromBody(reply, problem, metadata.requestId);
    }
    await requireSuccess(reply, 200, signal, metadata.requestId);
    return v2ControlReceiptObservation(await readJsonBody(reply, signal));
  });
  if (result.state === 'admitted') requireOriginalTarget(result.control, agent, response, intent);
  return result;
}

export function controlKeyHeaders(value: string | undefined) {
  try {
    const key = controlIdentifier(value);
    const headers = new Headers({ 'Idempotency-Key': key });
    if (headers.get('Idempotency-Key') !== key) throw new Error('header normalization changed key');
    return headers;
  } catch (cause) {
    throw new ValidationError(
      'idempotencyKey must be a retained nonblank header of at most 256 bytes, preserved exactly',
      { cause },
    );
  }
}

function requireOriginalTarget(
  result: V2ResponseControl,
  agent: string,
  response: string,
  intent: V2ResponseControlRequest,
) {
  if (
    result.control.receipt.agent_id !== agent ||
    result.target.response_id !== response ||
    result.target.turn_sequence !== intent.turn_sequence ||
    result.expected_agent_revision !== intent.expected_agent_revision
  )
    throw new ProtocolError('control receipt did not match the original target and observation');
}
export async function readCommand(config: ResolvedConfig, id: string, options: OperationOptions) {
  input(controlIdentifier, id);
  const result = await read(config, `/api/v2/commands/${segment(id)}`, v2CommandStatus, {
    ...options,
    cache: 'no-store',
  });
  if (result.receipt.command_id !== id)
    throw new ProtocolError('command receipt identity did not match the request');
  return result;
}
