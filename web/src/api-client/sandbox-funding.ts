import { ApiError, ProtocolError } from './errors.js';
import {
  array,
  enumeration,
  nullable,
  object,
  record,
  text,
  type Parser,
  type Output,
} from './schema.js';

export function closedObject<Fields extends Readonly<Record<string, Parser<unknown>>>>(
  fields: Fields,
) {
  const parse = object(fields);
  return (value: unknown) => {
    const source = record(value);
    if (
      Object.keys(source).length !== Object.keys(fields).length ||
      Object.keys(source).some((key) => !Object.hasOwn(fields, key))
    ) {
      throw new ProtocolError('unexpected Sandbox funding object members');
    }
    return parse(source);
  };
}

function boundedText(max: number) {
  return (value: unknown) => {
    const parsed = text(value);
    if (
      !parsed ||
      parsed.trim() !== parsed ||
      /\p{Cc}/u.test(parsed) ||
      new TextEncoder().encode(parsed).length > max
    ) {
      throw new ProtocolError('invalid Sandbox funding text value');
    }
    return parsed;
  };
}

const identifier = boundedText(256);

export function standingNumber(value: unknown): string {
  const parsed = text(value);
  const max = '9223372036854775807';
  if (!/^(0|[1-9][0-9]{0,18})$/.test(parsed) || (parsed.length === max.length && parsed > max)) {
    throw new ProtocolError('expected a canonical Sandbox standing number');
  }
  return parsed;
}

function topUpUrl(value: unknown): string {
  const parsed = boundedText(4096)(value);
  const url = URL.canParse(parsed) ? new URL(parsed) : undefined;
  if (!url || url.protocol !== 'https:' || url.username || url.password || parsed.includes('#')) {
    throw new ProtocolError('invalid Sandbox top-up URL');
  }
  return parsed;
}

export function isCreditStopRefusal(
  error: unknown,
): error is ApiError & { readonly status: 402; readonly code: 'insufficient_credits' } {
  return error instanceof ApiError && error.status === 402 && error.code === 'insufficient_credits';
}

export function creditStopRecoveryPage(error: unknown): string | undefined {
  if (!isCreditStopRefusal(error)) return undefined;
  const { recovery_actions, top_up_url } = error.extensions;
  return Array.isArray(recovery_actions) &&
    recovery_actions.length === 1 &&
    recovery_actions[0] === 'top_up' &&
    typeof top_up_url === 'string'
    ? top_up_url
    : undefined;
}

export function creditTopUpLink(
  value: string | undefined,
  trustedBillingUrl: string | undefined,
): string | undefined {
  if (!value || value !== trustedBillingUrl || !URL.canParse(value)) return undefined;
  const url = new URL(value);
  if (url.protocol !== 'https:' || value !== `${url.origin}/billing`) return undefined;
  url.searchParams.set('tab', 'billing');
  url.searchParams.set('action', 'topup');
  return url.href;
}

const recoveryActions = ['read_history', 'download_files', 'delete_sandbox', 'top_up'] as const;
const spendingActions = [
  'create_sandbox',
  'resume_sandbox',
  'new_conversation',
  'continue_compute',
] as const;
const restriction = enumeration('buffer_exceeded', 'service_limit', 'account_suspended');
const reason = enumeration(
  'ok',
  'within_negative_buffer',
  'buffer_exceeded',
  'service_limit',
  'account_suspended',
);
const standing = closedObject({
  schema_version(value) {
    if (value !== 1) throw new ProtocolError('unsupported Sandbox standing schema');
    return value;
  },
  owner_ref: closedObject({
    issuer: identifier,
    subject: identifier,
    kind: enumeration('user', 'organization'),
  }),
  account_ref: identifier,
  service_id: enumeration('cma-sandbox'),
  standing_revision: standingNumber,
  policy_version: identifier,
  funding_state: enumeration('normal', 'grace', 'restricted'),
  reason_code: reason,
  observed_at_ms: standingNumber,
  valid_until_ms: standingNumber,
  allowed_actions: array(enumeration(...recoveryActions, ...spendingActions)),
  usage_watermark: boundedText(4096),
  top_up_url: topUpUrl,
});

export type SandboxStanding = Output<typeof standing>;

export function parseSandboxStanding(value: unknown): SandboxStanding {
  const result = standing(value);
  const expected =
    result.funding_state === 'restricted'
      ? recoveryActions
      : [...recoveryActions, ...spendingActions];
  const actions = new Set(result.allowed_actions);
  const expectedState =
    result.reason_code === 'ok'
      ? 'normal'
      : result.reason_code === 'within_negative_buffer'
        ? 'grace'
        : 'restricted';
  const duration = BigInt(result.valid_until_ms) - BigInt(result.observed_at_ms);
  if (
    result.funding_state !== expectedState ||
    duration < 0n ||
    duration > 120_000n ||
    actions.size !== result.allowed_actions.length ||
    actions.size !== expected.length ||
    expected.some((action) => !actions.has(action))
  ) {
    throw new ProtocolError('inconsistent Sandbox standing decision');
  }
  return result;
}

export const restrictedFundingCode = 'sandbox_funding_restricted';
export const unavailableFundingCode = 'sandbox_funding_unavailable';

const problem = closedObject({
  error: closedObject({
    type: enumeration('invalid_request_error', 'server_error'),
    code: enumeration(restrictedFundingCode, unavailableFundingCode),
    message: identifier,
    param(value) {
      if (value !== null)
        throw new ProtocolError('expected a null Sandbox funding problem parameter');
      return value;
    },
    reason_code: enumeration(
      'buffer_exceeded',
      'service_limit',
      'account_suspended',
      'funding_unavailable',
    ),
    retryable(value) {
      if (typeof value !== 'boolean')
        throw new ProtocolError('invalid Sandbox funding retryability');
      return value;
    },
    account_ref: nullable(identifier),
    standing_revision: nullable(standingNumber),
    top_up_url: nullable(topUpUrl),
  }),
});

export class SandboxFundingError extends ApiError {
  constructor(
    status: 402 | 503,
    readonly funding: Output<typeof problem>['error'],
    requestId: string | undefined,
  ) {
    super(
      status,
      funding.message,
      funding.code,
      requestId,
      status === 503 ? 5000 : undefined,
      funding,
    );
  }
}

export function fundingProblem(response: Response, raw: unknown, requestId?: string) {
  const { error } = problem(raw);
  const authority = [error.account_ref, error.standing_revision, error.top_up_url];
  const current = authority.every((field) => field !== null);
  if (response.headers.has('x-cma-response-id')) {
    throw new ProtocolError('Sandbox funding refusal carried an accepted response ID');
  }
  if (
    response.status === 402 &&
    error.code === restrictedFundingCode &&
    error.type === 'invalid_request_error' &&
    error.retryable === false &&
    current
  ) {
    restriction(error.reason_code);
    return new SandboxFundingError(402, error, requestId);
  }
  if (
    response.status === 503 &&
    error.code === unavailableFundingCode &&
    error.type === 'server_error' &&
    error.retryable &&
    error.reason_code === 'funding_unavailable' &&
    (current || authority.every((field) => field === null)) &&
    response.headers.get('retry-after') === '5'
  ) {
    return new SandboxFundingError(503, error, requestId);
  }
  throw new ProtocolError('inconsistent Sandbox funding problem document');
}
