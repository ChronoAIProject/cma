import { ApiError, CmaError, ProtocolError, SandboxFundingError } from '@cma/client';

/**
 * What a failed request proves about the command that it carried.
 *
 * - `refused`: nothing happened, and nothing will. Only this answer releases the key. After any
 *   other answer, a new key could do the work twice.
 * - `uncertain`: it may have happened, or may still happen. The same key stays valid.
 * - `key-taken`: it may have happened, and repeating the key cannot tell. Look at the resource.
 */
export type CommandAnswer = 'refused' | 'uncertain' | 'key-taken';

/** The key names another request, or a first one that ended without a record of its result. */
const keyTaken = new Set([
  'agent_command_key_conflict',
  'idempotency_key_reused',
  'idempotency_recovery_required',
]);

/**
 * The server finds the earlier request by its key before it gives one of these, so they are
 * certain even after a lost answer. Their status alone would not be.
 */
const refusedAfterLookup = new Set([
  // 409
  'agent_command_not_admissible',
  'agent_not_ready',
  'bot_conflict',
  'queued_input_not_admitted',
  'queued_response_cancellation_not_admitted',
  'response_control_not_admitted',
  'response_interrupt_not_admitted',
  'sandbox_not_ready',
  'share_recipient_unavailable',
  'trigger_draft_changed',
  'trigger_not_published',
  'trigger_retired',
  'unsafe_interactive_share',
  'workspace_name_conflict',
  // 429, a full allowance and not a request limit
  'agent_limit_reached',
  'sandbox_limit_reached',
  'workspace_limit_reached',
  // 503
  'admission_paused',
  'sandbox_capacity_unavailable',
  'session_capacity_unavailable',
]);

/**
 * The server could not check who asks or count and record the request, so the request never
 * reached its endpoint.
 */
const neverReached = [
  'activity_admission_unavailable',
  'identity_unavailable',
  'request_budget_unavailable',
  'resource_request_unavailable',
];

/** The server gives these before it looks for the key, although their status says otherwise. */
const refusedBeforeLookup = new Set([
  ...neverReached,
  // It compares the model with the Agent's current one first.
  'model_mismatch',
]);

/** The browser throws these before it sends anything. */
const notSent = new Set([
  'AccountChanged',
  'AccountUnconfirmed',
  'CredentialError',
  'FundingDispatchDenied',
  'ValidationError',
]);

/**
 * What the codes of one endpoint prove beyond their status. Read them in the code of its server.
 * A code that can come from both places belongs to neither list, so that it stays uncertain after
 * a lost answer. So does a code that nobody has listed.
 */
export interface EndpointCodes {
  /** The server gives these only after it found the key free. Nothing happened, and nothing will. */
  readonly final: readonly string[];
  /** The server gives these before it looks for the key, so they say nothing about an earlier attempt. */
  readonly early?: readonly string[];
}

/** `earlier` says whether an attempt with the same key is still without an answer. */
export function commandAnswer(
  error: unknown,
  earlier: 'none' | 'unanswered',
  { final, early = [] }: EndpointCodes = { final: [] },
): CommandAnswer {
  // True of this attempt only. The earlier one may have succeeded.
  const thisAttemptRefused = earlier === 'none' ? 'refused' : 'uncertain';
  if (!(error instanceof ApiError))
    return error instanceof CmaError && notSent.has(error.name) ? thisAttemptRefused : 'uncertain';

  const { status, code = '' } = error;
  if (keyTaken.has(code)) return 'key-taken';
  if (refusedBeforeLookup.has(code) || early.includes(code)) return thisAttemptRefused;
  if (refusedAfterLookup.has(code) || final.includes(code)) return 'refused';
  // The same content was wrong the first time, too.
  if ([400, 413, 422].includes(status)) return 'refused';
  return [401, 402, 403, 404, 410, 429].includes(status) ? thisAttemptRefused : 'uncertain';
}

/**
 * With these answers the server only says that it could not look at the request now. They pass by
 * themselves, and then the same request brings the answer. So the page keeps offering it, because
 * a new key could do the work twice. The list is the same for all commands, and a definition cannot
 * add to it: a code that does not pass would leave a person without a way out.
 */
const passes = new Set([...neverReached, 'idempotency_in_flight', 'rate_limited']);

/** The server lost its way to the command or to its record, so it can still tell later. */
const lostItsWay = ['agent_owner_unavailable', 'store_failed'];

/** These pass, too. But they come from the endpoint, so a server that stores answers repeats them. */
const passesUnlessStored = new Set([
  ...lostItsWay,
  'agent_command_unavailable',
  'agent_operation_in_flight',
]);

/**
 * True if CMA answered a repeated request, but the answer proves nothing, and the same request
 * would bring it again. `stored` says that the server keeps its answers for the key.
 */
export function settlesNothing(error: unknown, stored: boolean): error is ApiError {
  // Another service answers about funding, and without a code the answer did not come from CMA.
  if (!(error instanceof ApiError) || error instanceof SandboxFundingError || !error.code)
    return false;
  if (error.status === 401 || passes.has(error.code)) return false;
  return stored || !passesUnlessStored.has(error.code);
}

/** True if a look at the resource will fail again, because it is gone, closed or unreadable. */
export function cannotLook(error: unknown): boolean {
  if (error instanceof ProtocolError) return true;
  return error instanceof ApiError && [403, 404, 410].includes(error.status);
}

/**
 * The server stopped working on the command with an error. The general REST commands store this
 * answer and repeat it for the same key, so only a look at the resource can tell what happened.
 */
export function endedWithError(error: unknown, codes?: EndpointCodes): boolean {
  // Another service answers about funding, so that says nothing about the command.
  if (!(error instanceof ApiError) || error instanceof SandboxFundingError) return false;
  // Without a code, the answer came from something between the browser and CMA.
  const { status, code = '' } = error;
  if (status < 500 || code === '' || lostItsWay.includes(code)) return false;
  return commandAnswer(error, 'none', codes) === 'uncertain';
}
