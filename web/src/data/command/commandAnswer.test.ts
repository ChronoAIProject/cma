import {
  ApiError,
  CmaError,
  CredentialError,
  ProtocolError,
  TransportError,
  ValidationError,
} from '@cma/client';
import { expect, it } from 'vitest';
import { FundingDispatchDenied } from '../fundingDispatchDenied';
import { fundingRefusal } from '../../test/sandboxFunding';
import {
  cannotLook,
  commandAnswer,
  endedWithError,
  settlesNothing,
  type CommandAnswer,
} from './commandAnswer';

/** The check of the account names its errors like this. It runs before the request. */
class AccountCheckFailed extends CmaError {
  constructor(name: 'AccountChanged' | 'AccountUnconfirmed') {
    super(name, 'The account check failed');
  }
}

const problem = (status: number, code?: string) => new ApiError(status, 'Problem', code);

/** The answer without an earlier attempt, and with an unanswered one. */
type Row = readonly [error: unknown, none: CommandAnswer, unanswered: CommandAnswer];

const always = (answer: CommandAnswer, ...errors: readonly unknown[]): readonly Row[] =>
  errors.map((error) => [error, answer, answer]);

const rows: readonly Row[] = [
  // The server looked up the key first, or the content itself is wrong.
  ...always(
    'refused',
    problem(400, 'invalid_request'),
    problem(413, 'request_too_large'),
    problem(422, 'invalid_response_input'),
    problem(422, 'capability_unsupported'),
    problem(422),
    problem(409, 'agent_command_not_admissible'),
    problem(409, 'agent_not_ready'),
    problem(409, 'bot_conflict'),
    problem(409, 'queued_input_not_admitted'),
    problem(409, 'queued_response_cancellation_not_admitted'),
    problem(409, 'response_control_not_admitted'),
    problem(409, 'response_interrupt_not_admitted'),
    problem(409, 'sandbox_not_ready'),
    problem(409, 'share_recipient_unavailable'),
    problem(409, 'trigger_draft_changed'),
    problem(409, 'trigger_not_published'),
    problem(409, 'trigger_retired'),
    problem(409, 'unsafe_interactive_share'),
    problem(409, 'workspace_name_conflict'),
    problem(429, 'agent_limit_reached'),
    problem(429, 'sandbox_limit_reached'),
    problem(429, 'workspace_limit_reached'),
    problem(503, 'admission_paused'),
    problem(503, 'sandbox_capacity_unavailable'),
    problem(503, 'session_capacity_unavailable'),
  ),
  // This attempt was refused before the server looked for an earlier one.
  ...[
    problem(401, 'session_renewal_required'),
    problem(402, 'owner_budget_exhausted'),
    fundingRefusal(402),
    problem(403, 'forbidden'),
    problem(404, 'agent_not_found'),
    problem(410, 'partition_agent_missing'),
    problem(422, 'model_mismatch'),
    problem(503, 'activity_admission_unavailable'),
    problem(503, 'identity_unavailable'),
    problem(503, 'request_budget_unavailable'),
    problem(503, 'resource_request_unavailable'),
    problem(429, 'rate_limited'),
    // The browser never sent it.
    new AccountCheckFailed('AccountChanged'),
    new AccountCheckFailed('AccountUnconfirmed'),
    new CredentialError('missing'),
    new FundingDispatchDenied(),
    new ValidationError('invalid'),
  ].map((error): Row => [error, 'refused', 'uncertain']),
  ...always(
    'uncertain',
    problem(408),
    problem(409, 'idempotency_in_flight'),
    problem(409, 'agent_operation_in_flight'),
    problem(409, 'some_new_code'),
    problem(409),
    problem(500),
    problem(502),
    problem(503, 'store_failed'),
    problem(503, 'agent_owner_unavailable'),
    problem(503, 'agent_command_unavailable'),
    fundingRefusal(503),
    problem(504),
    new TransportError('offline'),
    new ProtocolError('unreadable'),
    new DOMException('Stopped', 'AbortError'),
    new Error('unexpected'),
    undefined,
  ),
  // Routes disagree on the status of these codes, so the code decides.
  ...always(
    'key-taken',
    problem(409, 'idempotency_key_reused'),
    problem(422, 'idempotency_key_reused'),
    problem(409, 'agent_command_key_conflict'),
    problem(422, 'agent_command_key_conflict'),
    problem(409, 'idempotency_recovery_required'),
  ),
];

const cases = rows.map(([error, none, unanswered]) => {
  const { name, status, code } = (error ?? {}) as Partial<ApiError>;
  const title = [name ?? 'nothing', status, code].filter(Boolean).join(' ');
  return { title, error, none, unanswered };
});

it.each(cases)('$title is $none, and $unanswered after a lost answer', (row) => {
  expect(commandAnswer(row.error, 'none')).toBe(row.none);
  expect(commandAnswer(row.error, 'unanswered')).toBe(row.unanswered);
});

it.each([
  { error: problem(503, 'hierarchy_service_unavailable'), ended: true },
  { error: problem(500, 'internal_error'), ended: true },
  // The request never reached its endpoint, so an earlier one can still be on its way.
  { error: problem(503, 'activity_admission_unavailable'), ended: false },
  { error: problem(503, 'identity_unavailable'), ended: false },
  { error: problem(503, 'resource_request_unavailable'), ended: false },
  // Its server never reached the command.
  { error: problem(503, 'agent_owner_unavailable'), ended: false },
  { error: problem(503, 'store_failed'), ended: false },
  { error: problem(504), ended: false },
  { error: fundingRefusal(503), ended: false },
  // Nothing happened, or the key still tells.
  { error: problem(503, 'admission_paused'), ended: false },
  { error: problem(409, 'idempotency_in_flight'), ended: false },
  { error: new TransportError('offline'), ended: false },
])('$error.status $error.code ended with an error: $ended', ({ error, ended }) => {
  expect(endedWithError(error)).toBe(ended);
});

it('lets an endpoint say what its own codes prove', () => {
  const codes = { final: ['room_taken', 'room_broken'], early: ['reader_unknown', 'forbidden'] };
  const proof = (status: number, code: string) =>
    (['none', 'unanswered'] as const).map((earlier) =>
      commandAnswer(problem(status, code), earlier, codes),
    );
  // The server found the key free, so an earlier request with it never arrived or got this answer.
  expect(proof(409, 'room_taken')).toEqual(['refused', 'refused']);
  expect(proof(402, 'room_taken')).toEqual(['refused', 'refused']);
  // The status alone would end the question.
  expect(proof(400, 'reader_unknown')).toEqual(['refused', 'uncertain']);
  // The key itself still says more than any list.
  expect(proof(409, 'idempotency_key_reused')).toEqual(['key-taken', 'key-taken']);
  expect(proof(409, 'some_new_code')).toEqual(['uncertain', 'uncertain']);
  // An error that proves a refusal does not need a look.
  expect(endedWithError(problem(500, 'room_broken'))).toBe(true);
  expect(endedWithError(problem(500, 'room_broken'), codes)).toBe(false);
});

it.each([
  // The server would judge the same request in the same way again.
  { error: problem(403, 'forbidden'), stored: true, fresh: true },
  { error: problem(409, 'some_new_code'), stored: true, fresh: true },
  { error: problem(500, 'internal_error'), stored: true, fresh: true },
  { error: problem(422, 'model_mismatch'), stored: true, fresh: true },
  // It could not look at the request, and says so again only if it stores its answers.
  { error: problem(503, 'store_failed'), stored: true, fresh: false },
  { error: problem(503, 'agent_owner_unavailable'), stored: true, fresh: false },
  { error: problem(503, 'agent_command_unavailable'), stored: true, fresh: false },
  { error: problem(409, 'agent_operation_in_flight'), stored: true, fresh: false },
  // These come from in front of the endpoint and pass.
  { error: problem(401, 'session_renewal_required'), stored: false, fresh: false },
  { error: problem(409, 'idempotency_in_flight'), stored: false, fresh: false },
  { error: problem(429, 'rate_limited'), stored: false, fresh: false },
  { error: problem(503, 'activity_admission_unavailable'), stored: false, fresh: false },
  { error: problem(503, 'identity_unavailable'), stored: false, fresh: false },
  { error: problem(503, 'request_budget_unavailable'), stored: false, fresh: false },
  { error: problem(503, 'resource_request_unavailable'), stored: false, fresh: false },
  // CMA did not give these.
  { error: problem(504), stored: false, fresh: false },
  { error: fundingRefusal(402), stored: false, fresh: false },
  { error: new TransportError('offline'), stored: false, fresh: false },
])('$error.status $error.code settles nothing: $stored if stored, else $fresh', (row) => {
  expect(settlesNothing(row.error, true)).toBe(row.stored);
  expect(settlesNothing(row.error, false)).toBe(row.fresh);
});

it.each([
  { error: problem(403, 'forbidden'), ends: true },
  { error: problem(404, 'sandbox_not_found'), ends: true },
  { error: problem(410), ends: true },
  { error: new ProtocolError('unreadable'), ends: true },
  { error: problem(401), ends: false },
  { error: problem(429, 'rate_limited'), ends: false },
  { error: problem(503, 'store_failed'), ends: false },
  { error: new TransportError('offline'), ends: false },
])('a look cannot succeed after $error.name $error.status: $ends', ({ error, ends }) => {
  expect(cannotLook(error)).toBe(ends);
});
