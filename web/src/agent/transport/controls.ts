import { FundingDispatchDenied } from '../../data/fundingDispatchDenied';
import {
  ApiError,
  type V2ResponseControl,
  type V2ResponseControlCommand,
  type V2ResponseControls,
} from '@cma/client';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import type { ControlRecord } from './controlRecord';
import type { RequestRecovery } from './requestRecovery';
import { isIdentityChanged } from './identity';
import { readWithIdentity } from './privateRead';
import type { StopContinuation } from '../live/stop';
import type { StopOutcome } from './stopOutcome';

export class SteeringNotSubmittedError extends Error {
  constructor(cause: unknown) {
    super(cause instanceof Error ? cause.message : 'The steering request could not be submitted.', {
      cause,
    });
    this.name = 'SteeringNotSubmittedError';
  }
}

type CancelCommand = Extract<V2ResponseControlCommand, { type: 'cancel' }>;

export async function submitV2Control(
  session: AgentV2Session,
  target: ConversationState['responseBinding'],
  command: CancelCommand,
  key: string,
  signal: AbortSignal,
): Promise<StopOutcome>;
export async function submitV2Control(
  session: AgentV2Session,
  target: ConversationState['responseBinding'],
  command: Exclude<V2ResponseControlCommand, CancelCommand>,
  key: string,
  signal: AbortSignal,
  beforeFreshSubmit?: () => void,
): Promise<V2ResponseControl>;
export async function submitV2Control(
  session: AgentV2Session,
  target: ConversationState['responseBinding'],
  command: V2ResponseControlCommand,
  key: string,
  signal: AbortSignal,
  beforeFreshSubmit?: () => void,
): Promise<StopOutcome | V2ResponseControl> {
  const cancel = command.type === 'cancel';
  const submission = session.withRecovery(
    signal,
    (recovery) =>
      submitV2ControlAttempt(session, target, command, key, recovery, true, beforeFreshSubmit),
    cancel,
  );
  return cancel ? waitForStop(submission) : submission;
}

/**
 * A response can remain active while the Agent revision advances with tool
 * progress. Rebase one definitive stale-revision refusal onto a fresh
 * observation before surfacing an error to the user. The first request has no
 * durable receipt in this case, so replacing its local journal entry is safe.
 */
async function submitV2ControlAttempt(
  session: AgentV2Session,
  target: ConversationState['responseBinding'],
  command: V2ResponseControlCommand,
  key: string,
  recovery: RequestRecovery,
  allowRevisionRetry: boolean,
  beforeFreshSubmit?: () => void,
): Promise<StopOutcome | V2ResponseControl> {
  const signal = recovery.signal;
  if (
    command.type !== 'cancel' ||
    target === undefined ||
    session.journal.readControl()?.commandId === null
  )
    await recovery.retry(() => authorize(session, command, signal));
  if (target === undefined) throw new Error('This turn does not support response controls.');
  const retained = session.journal.readControl();
  let intent: ControlRecord;
  const retainOnDispatch = retained?.commandId !== null && command.type === 'steer';
  if (retained?.commandId === null) {
    if (
      retained.responseId !== target.responseId ||
      retained.body.turn_sequence !== target.turnSequence ||
      JSON.stringify(retained.body.command) !== JSON.stringify(command)
    )
      throw new Error('Recover your pending action before requesting a different action.');
    intent = retained;
  } else {
    const observed = await recovery.retry(async (retry) => {
      if (command.type === 'cancel') return observeCancelTarget(session, target, recovery);
      if (retry > 0) await authorize(session, command, signal);
      return session.responses.observeControls(session.journal.agentId, target.responseId, {
        signal,
        timeoutMs: recovery.timeoutMs,
      });
    });
    if (observed.target?.turn_sequence !== target.turnSequence || !observed.target_active)
      throw new Error(
        'This response is no longer active. Its recorded outcome is available in the conversation.',
      );
    if (command.type === 'cancel' && !observed.runtime_support.cancel)
      throw new Error('This Agent’s runtime does not support stopping this response.');
    beforeFreshSubmit?.();
    const prepared: ControlRecord = {
      key,
      responseId: target.responseId,
      commandId: null,
      body: {
        turn_sequence: target.turnSequence,
        expected_agent_revision: observed.agent_revision,
        command,
      },
    };
    intent = retainOnDispatch
      ? prepared
      : session.journal.retainControl(
          prepared,
          command.type === 'cancel' ? target.commandId : undefined,
        );
  }
  if (command.type === 'cancel')
    return retained?.commandId === null
      ? recoverStop(session, intent, recovery)
      : sendStopWithReplacement(session, intent, recovery);
  try {
    return await send(session, intent, recovery, {
      lookupReceipt: retained?.commandId === null,
      clearDefinitiveRefusal: false,
      retainOnDispatch,
      beforeFreshSubmit,
    });
  } catch (error) {
    if (error instanceof FundingDispatchDenied || error instanceof SteeringNotSubmittedError)
      throw error;
    if (allowRevisionRetry && !recovery.retried && controlNotAdmitted(error)) {
      session.journal.refusedControl(intent.key);
      session.takeFirstReplyControls();
      return submitV2ControlAttempt(
        session,
        target,
        command,
        retryKey(),
        recovery,
        false,
        beforeFreshSubmit,
      );
    }
    if (isDefinitiveRefusal(error)) session.journal.refusedControl(intent.key);
    throw error;
  }
}

export async function observeCancelTarget(
  session: AgentV2Session,
  target: NonNullable<ConversationState['responseBinding']>,
  recovery: RequestRecovery,
) {
  const prior = session.takeFirstReplyControls();
  if (
    prior?.target?.response_id === target.responseId &&
    prior.target.turn_sequence === target.turnSequence &&
    prior.response.receipt.command_id === target.commandId
  ) {
    await session.authorizeCancel(recovery.signal);
    return prior;
  }
  const observed = await readCancelControls(session, target.responseId, recovery);
  if (observed.response.receipt.command_id !== target.commandId)
    throw new Error(
      'The response target changed. Review the conversation before sending another input.',
    );
  return observed;
}

async function readCancelControls(
  session: AgentV2Session,
  responseId: string,
  recovery: RequestRecovery,
  timeoutMs = recovery.timeoutMs,
) {
  const observed = await readWithIdentity(
    (signal) => session.authorizeCancel(signal),
    (signal) =>
      session.responses.observeControls(session.journal.agentId, responseId, {
        signal,
        timeoutMs,
      }),
    recovery.signal,
  );
  session.journal.read();
  return observed;
}

function retainsControl(session: AgentV2Session, intent: ControlRecord) {
  const retained = session.journal.readControl();
  return (
    retained?.key === intent.key &&
    retained.responseId === intent.responseId &&
    retained.commandId === intent.commandId &&
    JSON.stringify(retained.body) === JSON.stringify(intent.body)
  );
}

/** The saved request is no longer the one this step started with. */
function replacedStop(session: AgentV2Session, intent: ControlRecord): StopOutcome {
  const current = session.journal.readControl();
  if (current?.key !== intent.key) return { kind: 'over' };
  if (current.commandId === null || JSON.stringify(current.body) !== JSON.stringify(intent.body))
    throw retainedControlChanged();
  return { kind: 'accepted', control: { receipt: { command_id: current.commandId } } };
}

function retainedControlChanged() {
  return new Error('The retained control changed while its receipt was being recovered.');
}

/** Show the server's acceptance. The caller has verified the account since receiving it. */
function acceptStop(
  session: AgentV2Session,
  intent: ControlRecord,
  commandId: string,
): StopOutcome {
  if (!retainsControl(session, intent)) return replacedStop(session, intent);
  session.journal.acceptedControl(intent.key, commandId);
  return { kind: 'accepted', control: { receipt: { command_id: commandId } } };
}

interface StopCheck extends Pick<RequestRecovery, 'signal' | 'timeoutMs'> {
  /** The page asks when it opens. Nobody pressed anything. */
  readonly automatic?: boolean;
}

function authorizeCheck(session: AgentV2Session, { signal, automatic }: StopCheck) {
  return automatic ? session.authorizeStopLookup(signal) : session.authorizeCancel(signal);
}

/** Find the acceptance in storage or on the server. The caller has just verified the account. */
async function confirmStop(
  session: AgentV2Session,
  intent: ControlRecord,
  recovery: StopCheck,
): Promise<StopOutcome> {
  const saved = session.journal.readStopRecovery(intent);
  if (saved?.phase === 'accepted') return acceptStop(session, intent, saved.commandId);
  const receipt = await lookupStopReceipt(session, intent, recovery);
  if (!receipt) return { kind: 'unconfirmed' };
  const commandId = receipt.control.receipt.command_id;
  session.journal.keepStopReceipt(intent, commandId);
  await authorizeCheck(session, recovery);
  return acceptStop(session, intent, commandId);
}

/**
 * Read what became of a saved Stop. This never submits: reopening a view and
 * "Check status" both end here.
 */
export async function checkStop(
  session: AgentV2Session,
  intent: ControlRecord,
  recovery: StopCheck,
): Promise<StopOutcome> {
  await authorizeCheck(session, recovery);
  if (!retainsControl(session, intent)) return replacedStop(session, intent);
  // A refusal is final for this key, so there is no receipt to look for.
  if (session.journal.readStopRecovery(intent)?.phase === 'refused') return { kind: 'unconfirmed' };
  const outcome = await confirmStop(session, intent, recovery);
  if (
    outcome.kind === 'unconfirmed' &&
    session.journal.readStopRecovery(intent)?.phase === 'sending'
  ) {
    await authorizeCheck(session, recovery);
    session.journal.releaseStop(intent);
  }
  return outcome;
}

/** Continue the saved Stop. `check` never submits it. */
export function continueV2Stop(
  session: AgentV2Session,
  signal: AbortSignal,
  action: StopContinuation,
): Promise<StopOutcome> {
  return waitForStop(
    session.withRecovery(signal, async (recovery): Promise<StopOutcome> => {
      const intent = session.journal.readControl();
      if (intent?.commandId !== null || intent.body.command.type !== 'cancel')
        return { kind: 'over' };
      return action === 'check'
        ? checkStop(session, intent, recovery)
        : recoverStop(session, intent, recovery);
    }),
  );
}

/** Continue whatever action is saved. */
export async function recoverV2Control(
  session: AgentV2Session,
  signal: AbortSignal,
  requireFunding?: () => void,
): Promise<StopOutcome> {
  if (session.journal.readControl()?.body.command.type === 'cancel')
    return continueV2Stop(session, signal, 'retry');
  return session.withRecovery(
    signal,
    async (recovery): Promise<StopOutcome> => {
      const intent = session.journal.readControl();
      if (intent?.commandId !== null) return { kind: 'over' };
      const { control } = await send(session, intent, recovery, {
        lookupReceipt: true,
        beforeFreshSubmit: requireFunding,
      });
      return { kind: 'accepted', control };
    },
    false,
  );
}

/** The time the server named for the next attempt, if it named one. */
export function serverRetryAt(error: unknown): number | undefined {
  return error instanceof ApiError && error.retryAfterMs !== undefined
    ? Date.now() + error.retryAfterMs
    : undefined;
}

/** A busy answer that outlasts this action leaves the Stop waiting, not failed. */
async function waitForStop<T>(
  stop: Promise<T>,
): Promise<T | Extract<StopOutcome, { kind: 'waiting' }>> {
  try {
    return await stop;
  } catch (error) {
    const retryAt = serverRetryAt(error);
    if (retryAt === undefined) throw error;
    return { kind: 'waiting', retryAt };
  }
}

async function observeOriginalStop(
  session: AgentV2Session,
  intent: ControlRecord,
  recovery: RequestRecovery,
  sourceCommandId: string | undefined,
): Promise<StopOutcome | { readonly kind: 'active'; readonly controls: V2ResponseControls }> {
  const timeoutMs = recovery.timeoutMs ?? 5000;
  const controls = await readCancelControls(session, intent.responseId, recovery, timeoutMs);
  if (!retainsControl(session, intent)) return replacedStop(session, intent);
  if (
    !controls.target_active ||
    controls.target?.turn_sequence !== intent.body.turn_sequence ||
    (sourceCommandId !== undefined && controls.response.receipt.command_id !== sourceCommandId)
  ) {
    session.journal.updatePendingStop(intent.key, null);
    return { kind: 'over' };
  }
  return { kind: 'active', controls };
}

async function requireOriginalStopAccess(
  session: AgentV2Session,
  cancelSupported: boolean,
  recovery: RequestRecovery,
) {
  if (!cancelSupported)
    throw new Error('This Agent’s runtime does not support stopping this response.');
  await session.requireStopAccess(recovery.signal, recovery.timeoutMs ?? 5000);
  recovery.checkDeadline();
}

async function recoverStop(
  session: AgentV2Session,
  intent: ControlRecord,
  recovery: RequestRecovery,
  allowReplay = true,
): Promise<StopOutcome> {
  const saved = session.journal.readStopRecovery(intent);
  const retryAt = session.journal.stopRepeatableAt(intent);
  if (retryAt !== undefined) return { kind: 'waiting', retryAt };
  await session.authorizeCancel(recovery.signal);
  if (!retainsControl(session, intent)) return replacedStop(session, intent);
  if (saved?.phase !== 'refused') {
    const known = await confirmStop(session, intent, recovery);
    if (known.kind !== 'unconfirmed' || !session.journal.releaseStop(intent)) return known;
  }
  const observed = await observeOriginalStop(session, intent, recovery, saved?.sourceCommandId);
  if (observed.kind !== 'active') return observed;
  // Today's server authorization still applies to an identical replay.
  await requireOriginalStopAccess(session, observed.controls.runtime_support.cancel, recovery);
  if (!retainsControl(session, intent)) return replacedStop(session, intent);
  if (saved?.phase !== 'refused')
    return sendStopWithReplacement(session, intent, recovery, allowReplay);
  const revision = observed.controls.agent_revision;
  if (saved.sourceCommandId === undefined || revision <= intent.body.expected_agent_revision) {
    if (saved.sourceCommandId === undefined) session.journal.refusedControl(intent.key);
    throw new ApiError(
      409,
      'The action didn’t go through. Please try again.',
      'response_control_not_admitted',
    );
  }
  const next = {
    ...intent,
    key: retryKey(),
    body: { ...intent.body, expected_agent_revision: revision },
  };
  return session.journal.updatePendingStop(intent.key, next, saved.sourceCommandId)
    ? sendStop(session, next, recovery)
    : replacedStop(session, intent);
}

async function sendStopWithReplacement(
  session: AgentV2Session,
  intent: ControlRecord,
  recovery: RequestRecovery,
  allowReplay = true,
): Promise<StopOutcome> {
  try {
    return await sendStop(session, intent, recovery);
  } catch (error) {
    const saved = session.journal.readStopRecovery(intent);
    if (
      allowReplay &&
      saved?.phase === 'pending' &&
      retainsControl(session, intent) &&
      (isControlConflict(error) || (await recovery.waitToRetry(error, busyResponseControl(error))))
    )
      return recoverStop(session, intent, recovery, false);
    if (!controlNotAdmitted(error)) throw error;
    if (saved?.phase !== 'refused') throw error;
    if (saved.sourceCommandId === undefined) {
      if (retainsControl(session, intent)) session.journal.refusedControl(intent.key);
      throw error;
    }
    return recoverStop(session, intent, recovery);
  }
}

async function sendStop(
  session: AgentV2Session,
  intent: ControlRecord,
  recovery: RequestRecovery,
): Promise<StopOutcome> {
  await session.authorizeCancel(recovery.signal);
  recovery.checkDeadline();
  let finish: ReturnType<AgentV2Session['journal']['beginStopDispatch']> | undefined;
  let commandId: string;
  try {
    const { control } = await session.responses.submitControl(
      session.journal.agentId,
      intent.responseId,
      intent.body,
      {
        idempotencyKey: intent.key,
        signal: recovery.signal,
        timeoutMs: recovery.timeoutMs ?? 5000,
        beforeDispatch: () => {
          finish = session.journal.beginStopDispatch(intent);
        },
      },
    );
    commandId = control.receipt.command_id;
  } catch (error) {
    const retryAt = serverRetryAt(error);
    if (controlNotAdmitted(error)) finish?.('refused', retryAt);
    else if (isDefinitiveRefusal(error)) {
      finish?.();
      if (retainsControl(session, intent)) session.journal.refusedControl(intent.key);
    } else finish?.('pending', retryAt);
    throw error;
  }
  finish?.();
  // Keep the receipt first. A failed account check then costs only its display.
  session.journal.keepStopReceipt(intent, commandId);
  await recovery.retry(() => session.authorizeCancel(recovery.signal));
  recovery.checkDeadline();
  return acceptStop(session, intent, commandId);
}

async function lookupStopReceipt(
  session: AgentV2Session,
  { key, responseId, body }: ControlRecord,
  recovery: Pick<RequestRecovery, 'signal' | 'timeoutMs'>,
) {
  if (body.command.type !== 'cancel') return;
  try {
    const receipt = await session.responses.lookupControlReceipt(
      session.journal.agentId,
      responseId,
      { ...body, command: body.command },
      { idempotencyKey: key, signal: recovery.signal, timeoutMs: recovery.timeoutMs ?? 5000 },
    );
    if (receipt.state === 'admitted') return receipt.control;
  } catch (error) {
    // Older servers and servers with lookup disabled return 404.
    if (!(error instanceof ApiError && error.status === 404)) throw error;
  }
}

function retryKey(): string {
  return typeof crypto.randomUUID === 'function'
    ? crypto.randomUUID()
    : `control-retry-${String(Date.now())}-${String(Math.random()).slice(2)}`;
}

function authorize(
  session: AgentV2Session,
  command: V2ResponseControlCommand | undefined,
  signal: AbortSignal,
) {
  return command?.type === 'cancel' ? session.authorizeCancel(signal) : session.authorize(signal);
}

function controlNotAdmitted(error: unknown): error is ApiError {
  return (
    error instanceof ApiError &&
    error.status === 409 &&
    error.code === 'response_control_not_admitted'
  );
}

function isControlConflict(error: unknown): error is ApiError {
  return (
    error instanceof ApiError && error.status === 409 && error.code === 'response_control_conflict'
  );
}

function isDefinitiveRefusal(error: unknown): error is ApiError {
  return (
    controlNotAdmitted(error) ||
    (error instanceof ApiError && error.status === 422 && error.code === 'invalid_control_request')
  );
}

function busyResponseControl(error: unknown): boolean {
  return (
    error instanceof ApiError && error.status === 503 && error.code === 'response_control_busy'
  );
}

export function retryResponseControl(error: unknown): boolean {
  return busyResponseControl(error) || isControlConflict(error);
}

async function send(
  session: AgentV2Session,
  intent: ControlRecord,
  recovery: RequestRecovery,
  options: {
    lookupReceipt: boolean;
    clearDefinitiveRefusal?: boolean;
    retainOnDispatch?: boolean;
    beforeFreshSubmit?: () => void;
  },
) {
  const { signal } = recovery;
  const { body } = intent;
  let dispatched = options.lookupReceipt;
  const requireRetained = () => {
    if ((!options.retainOnDispatch || dispatched) && !retainsControl(session, intent))
      throw retainedControlChanged();
  };
  const steer = body.command.type === 'steer';
  try {
    await session.authorize(signal);
    requireRetained();
    if (!steer) dispatched = true;
    const accepted = await session.responses.submitControl(
      session.journal.agentId,
      intent.responseId,
      body,
      {
        idempotencyKey: intent.key,
        signal,
        timeoutMs: recovery.timeoutMs,
        beforeDispatch: steer
          ? () => {
              requireRetained();
              session.journal.recordSpendingDispatch('steer', intent.key, () => {
                options.beforeFreshSubmit?.();
                if (options.retainOnDispatch && !dispatched) {
                  const retained = session.journal.retainControl(intent);
                  if (retained.key !== intent.key)
                    throw new Error(
                      'Recover your pending action before requesting a different action.',
                    );
                }
              });
              dispatched = true;
            }
          : undefined,
      },
    );
    await session.authorize(signal);
    requireRetained();
    session.journal.acceptedControl(intent.key, accepted.control.receipt.command_id);
    return accepted;
  } catch (error) {
    if (isIdentityChanged(signal.aborted ? signal.reason : error)) throw error;
    if (!dispatched && steer) {
      if (retainsControl(session, intent)) session.journal.refusedControl(intent.key);
      if (error instanceof FundingDispatchDenied) throw error;
      throw new SteeringNotSubmittedError(error);
    }
    if (options.clearDefinitiveRefusal !== false && isDefinitiveRefusal(error))
      session.journal.refusedControl(intent.key);
    throw error;
  }
}
