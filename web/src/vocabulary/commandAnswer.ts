import { ApiError, CmaError } from '@cma/client';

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
  'queued_input_not_admitted',
  'queued_response_cancellation_not_admitted',
  'response_control_not_admitted',
  'response_interrupt_not_admitted',
  'sandbox_not_ready',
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
const notSent = new Set(['CredentialError', 'FundingDispatchDenied', 'ValidationError']);

/** `earlier` says whether an attempt with the same key is still without an answer. */
export function commandAnswer(error: unknown, earlier: 'none' | 'unanswered'): CommandAnswer {
  // True of this attempt only. The earlier one may have succeeded.
  const thisAttemptRefused = earlier === 'none' ? 'refused' : 'uncertain';
  if (!(error instanceof ApiError))
    return error instanceof CmaError && notSent.has(error.name) ? thisAttemptRefused : 'uncertain';

  const { status, code = '' } = error;
  if (keyTaken.has(code)) return 'key-taken';
  if (refusedAfterLookup.has(code)) return 'refused';
  // The server compares the model with the Agent's current one before it looks up the key.
  if (code === 'model_mismatch') return thisAttemptRefused;
  // The same content was wrong the first time, too.
  if ([400, 413, 422].includes(status)) return 'refused';
  return [401, 402, 403, 404, 410, 429].includes(status) ? thisAttemptRefused : 'uncertain';
}
