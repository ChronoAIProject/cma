import { ApiError, CmaError, SandboxFundingError } from '@cma/client';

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
export const refusedAfterLookup: ReadonlySet<string> = new Set([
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

/** The browser throws these before it sends anything. */
const notSent = new Set([
  'AccountChanged',
  'AccountUnconfirmed',
  'CredentialError',
  'FundingDispatchDenied',
  'ValidationError',
]);

/** `earlier` says whether an attempt with the same key is still without an answer. */
export function commandAnswer(error: unknown, earlier: 'none' | 'unanswered'): CommandAnswer {
  // True of this attempt only. The earlier one may have succeeded.
  const thisAttemptRefused = earlier === 'none' ? 'refused' : 'uncertain';
  if (!(error instanceof ApiError))
    return error instanceof CmaError && notSent.has(error.name) ? thisAttemptRefused : 'uncertain';

  const { status, code = '' } = error;
  if (keyTaken.has(code)) return 'key-taken';
  if (refusedAfterLookup.has(code)) return 'refused';
  // Neither says anything about an earlier request with this key.
  if (code === 'model_mismatch' || code === 'sandbox_checkpoint_in_progress')
    return thisAttemptRefused;
  // The same content was wrong the first time, too.
  if ([400, 413, 422].includes(status)) return 'refused';
  // The browser signs in with a cookie, and the server checks these before it stores anything. So
  // they are taken for certain, with one exception: it checks the access once more after it has
  // stored a message. If that was withdrawn in this moment, a stored message counts as refused. A
  // client whose bearer token can expire has to look up its key first.
  return [401, 402, 403, 404, 410, 429].includes(status) ? thisAttemptRefused : 'uncertain';
}

/** The server lost its way to the command or to its record, so it can still tell later. */
const lostItsWay = new Set(['agent_owner_unavailable', 'store_failed']);

/**
 * The server stopped working on the command with an error. The general REST commands store this
 * answer and repeat it for the same key, so only a look at the resource can tell what happened.
 */
export function endedWithError(error: unknown): boolean {
  // Another service answers about funding, so that says nothing about the command.
  if (!(error instanceof ApiError) || error instanceof SandboxFundingError) return false;
  // Without a code, the answer came from something between the browser and CMA.
  const { status, code = '' } = error;
  if (status < 500 || code === '' || lostItsWay.has(code)) return false;
  return commandAnswer(error, 'none') === 'uncertain';
}
