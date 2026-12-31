import {
  fundingProblem,
  restrictedFundingCode,
  unavailableFundingCode,
} from './sandbox-funding.js';
import { responseRequestId } from './config.js';
import { ApiError, ProtocolError } from './errors.js';
import { MAX_REVOCATION_LINK_LENGTH } from './resource-revocation-links.js';
import { retryAfterMilliseconds } from './retryAfter.js';

/** Decode an already bounded JSON body while retaining HTTP correlation and retry metadata. */
export function errorFromBody(
  response: Response,
  raw: unknown,
  requestId = responseRequestId(response),
): ApiError | ProtocolError {
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) {
    return new ProtocolError(`HTTP ${String(response.status)} problem document was not an object`);
  }

  const body = raw as Record<string, unknown>;
  if (typeof body.status === 'number' && body.status !== response.status) {
    return new ProtocolError(
      `problem status ${String(body.status)} did not match HTTP ${String(response.status)}`,
    );
  }
  if (
    'error' in body &&
    nonEmptyText(body.detail) === undefined &&
    nonEmptyText(body.title) === undefined
  ) {
    const error = body.error;
    if (
      typeof error === 'string' &&
      Object.keys(body).length === 1 &&
      [
        'invalid_media_continuation',
        'media_continuation_refused',
        'media_continuation_conflict',
        'media_attachment_not_found',
        'media_agent_not_ready',
        'media_too_large',
        'media_continuation_unavailable',
        'media_upload_capacity',
      ].includes(error)
    )
      return new ApiError(
        response.status,
        error,
        error,
        requestId,
        retryAfterMilliseconds(response),
      );
    if (typeof error !== 'object' || error === null || Array.isArray(error))
      return new ProtocolError('Responses error envelope is invalid');
    const value = error as Record<string, unknown>;
    const message = nonEmptyText(value.message);
    const code = nonEmptyText(value.code);
    if (code === restrictedFundingCode || code === unavailableFundingCode) {
      try {
        return fundingProblem(response, raw, requestId);
      } catch (cause) {
        if (cause instanceof ProtocolError) return cause;
        throw cause;
      }
    }
    if (
      message === undefined ||
      code === undefined ||
      nonEmptyText(value.type) === undefined ||
      (value.param !== null && typeof value.param !== 'string')
    )
      return new ProtocolError('Responses error fields are invalid');
    return new ApiError(
      response.status,
      message,
      code,
      requestId,
      retryAfterMilliseconds(response),
      Object.freeze({
        type: value.type,
        param: value.param,
        ...(code === 'insufficient_credits' &&
        response.status === 402 &&
        Array.isArray(value.recovery_actions) &&
        value.recovery_actions.length === 1 &&
        value.recovery_actions[0] === 'top_up' &&
        typeof value.top_up_url === 'string'
          ? { recovery_actions: ['top_up'], top_up_url: value.top_up_url }
          : {}),
      }),
    );
  }
  const code = nonEmptyText(body.code);
  const detail = nonEmptyText(body.detail);
  const message = detail ?? nonEmptyText(body.title);
  if (message === undefined) {
    return new ProtocolError(`HTTP ${String(response.status)} problem document carried no detail`);
  }
  const standard = new Set(['type', 'title', 'status', 'detail', 'instance', 'code']);
  const extensions = Object.freeze(
    Object.fromEntries(Object.entries(body).filter(([key]) => !standard.has(key))),
  );
  const statusLink =
    code === 'resource_revocation_pending' && response.status === 409
      ? response.headers.get('link')
      : null;
  return new ApiError(
    response.status,
    message,
    code,
    requestId,
    retryAfterMilliseconds(response),
    extensions,
    statusLink !== null && statusLink.length <= MAX_REVOCATION_LINK_LENGTH ? statusLink : undefined,
    nonEmptyText(body.type),
    detail,
  );
}

function nonEmptyText(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() !== '' ? value : undefined;
}
