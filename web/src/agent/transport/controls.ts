import { FundingDispatchDenied } from '../../data/fundingDispatchDenied';
import { ApiError, type V2ResponseControlCommand, type V2ResponseControl } from '@cma/client';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import type { ControlRecord } from './controlRecord';
import type { RequestRecovery } from './requestRecovery';
import { isIdentityChanged } from './identity';

export class SteeringNotSubmittedError extends Error {
  constructor(cause: unknown) {
    super(cause instanceof Error ? cause.message : 'The steering request could not be submitted.', {
      cause,
    });
    this.name = 'SteeringNotSubmittedError';
  }
}

export async function submitV2Control(
  session: AgentV2Session,
  target: ConversationState['responseBinding'],
  command: V2ResponseControlCommand,
  key: string,
  signal: AbortSignal,
  beforeFreshSubmit?: () => void,
): Promise<V2ResponseControl> {
  return session.withRecovery(
    signal,
    (recovery) =>
      submitV2ControlAttempt(session, target, command, key, recovery, true, beforeFreshSubmit),
    command.type === 'cancel',
  );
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
): Promise<V2ResponseControl> {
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
    intent = retainOnDispatch ? prepared : session.journal.retainControl(prepared);
  }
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
    if (
      allowRevisionRetry &&
      !recovery.retried &&
      error instanceof ApiError &&
      error.status === 409 &&
      error.code === 'response_control_not_admitted'
    ) {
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
  const attempt = new AbortController();
  const abort = () => attempt.abort(recovery.signal.reason);
  recovery.signal.throwIfAborted();
  recovery.signal.addEventListener('abort', abort, { once: true });
  try {
    // Both reads are fresh. Keep the observation private until identity succeeds;
    // send() still fences the POST and its receipt with separate fresh checks.
    const [, observed] = await Promise.all([
      session.authorizeCancel(attempt.signal),
      Promise.resolve().then(() =>
        session.responses.observeControls(session.journal.agentId, target.responseId, {
          signal: attempt.signal,
          timeoutMs: recovery.timeoutMs,
        }),
      ),
    ]);
    attempt.signal.throwIfAborted();
    session.journal.read();
    if (observed.response.receipt.command_id !== target.commandId)
      throw new Error(
        'The response target changed. Review the conversation before sending another input.',
      );
    return observed;
  } finally {
    recovery.signal.removeEventListener('abort', abort);
    // A failed read cancels its sibling; Promise.all already handles both errors.
    attempt.abort();
  }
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

/** Reopening a view may confirm its saved Stop, but must never submit one. */
export async function checkRestoredStop(
  session: AgentV2Session,
  intent: ControlRecord,
  signal: AbortSignal,
) {
  const { key, responseId, body } = intent;
  if (body.command.type !== 'cancel' || intent.commandId !== null) return;
  await session.authorizeCancel(signal);
  if (!retainsControl(session, intent)) return;
  const receipt = await session.responses.lookupControlReceipt(
    session.journal.agentId,
    responseId,
    { ...body, command: body.command },
    { idempotencyKey: key, signal, timeoutMs: 5000 },
  );
  if (receipt.state !== 'admitted') return;
  await session.authorizeCancel(signal);
  if (retainsControl(session, intent))
    session.journal.acceptedControl(key, receipt.control.control.receipt.command_id);
}

export async function recoverV2Control(
  session: AgentV2Session,
  signal: AbortSignal,
  requireFunding?: () => void,
): Promise<void> {
  const cancel = session.journal.readControl()?.body.command.type === 'cancel';
  return session.withRecovery(
    signal,
    async (recovery) => {
      const recoverySignal = recovery.signal;
      recoverySignal.throwIfAborted();
      const intent = session.journal.readControl();
      if (intent?.commandId === null)
        await send(session, intent, recovery, {
          lookupReceipt: true,
          beforeFreshSubmit: requireFunding,
        });
    },
    cancel,
  );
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

function isDefinitiveRefusal(error: unknown): error is ApiError {
  return (
    error instanceof ApiError &&
    ((error.status === 409 && error.code === 'response_control_not_admitted') ||
      (error.status === 422 && error.code === 'invalid_control_request'))
  );
}

function busyResponseControl(error: unknown): boolean {
  return (
    error instanceof ApiError && error.status === 503 && error.code === 'response_control_busy'
  );
}

export function retryResponseControl(error: unknown, allowConflict = true): boolean {
  return (
    busyResponseControl(error) ||
    (allowConflict &&
      error instanceof ApiError &&
      error.status === 409 &&
      error.code === 'response_control_conflict')
  );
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
  const cancel = body.command.type === 'cancel' ? { ...body, command: body.command } : undefined;
  const observe = cancel ? session.stopRetry.begin(intent.key) : undefined;
  let lookupReceipt = options.lookupReceipt;
  let busy = false;
  let accepted: V2ResponseControl | undefined;
  const requireRetained = () => {
    if ((!options.retainOnDispatch || lookupReceipt) && !retainsControl(session, intent))
      throw new Error('The retained control changed while its receipt was being recovered.');
  };
  const authorizeRetained = async () => {
    await authorize(session, body.command, signal);
    recovery.checkDeadline();
    requireRetained();
  };
  const steer = body.command.type === 'steer';
  const beforeDispatch = () => {
    requireRetained();
    session.journal.recordSpendingDispatch('steer', intent.key, () => {
      options.beforeFreshSubmit?.();
      if (options.retainOnDispatch && !lookupReceipt) {
        const retained = session.journal.retainControl(intent);
        if (retained.key !== intent.key)
          throw new Error('Recover your pending action before requesting a different action.');
      }
    });
    lookupReceipt = true;
  };
  const sendAttempt = async () => {
    if (accepted === undefined) {
      await authorizeRetained();
      if (busy) observe?.({ phase: 'retrying' });
      if (cancel && lookupReceipt) {
        try {
          const receipt = await session.responses.lookupControlReceipt(
            session.journal.agentId,
            intent.responseId,
            cancel,
            { idempotencyKey: intent.key, signal, timeoutMs: recovery.timeoutMs ?? 5000 },
          );
          if (receipt.state === 'admitted') accepted = receipt.control;
        } catch (error) {
          // Older servers and servers with lookup disabled return 404.
          if (!(error instanceof ApiError && error.status === 404)) throw error;
        }
        if (accepted === undefined) await authorizeRetained();
      }
      if (accepted === undefined) {
        if (!steer) {
          if (!lookupReceipt) options.beforeFreshSubmit?.();
          lookupReceipt = true;
        }
        try {
          accepted = await session.responses.submitControl(
            session.journal.agentId,
            intent.responseId,
            body,
            {
              idempotencyKey: intent.key,
              signal,
              timeoutMs: recovery.timeoutMs,
              beforeDispatch: steer ? beforeDispatch : undefined,
            },
          );
        } catch (error) {
          busy ||= observe !== undefined && busyResponseControl(error);
          // Generic conflicts can hide an already-admitted receipt behind a fresh
          // authority/revision fence, including browser transport retries. Only a
          // definitive no-admission code or invalid body permits replacement.
          if (options.clearDefinitiveRefusal !== false && isDefinitiveRefusal(error))
            session.journal.refusedControl(intent.key);
          throw error;
        }
      }
    }
    await authorizeRetained();
    session.journal.acceptedControl(intent.key, accepted.control.receipt.command_id);
    // Admission or delivery does not end the displayed turn. Only durable replay does.
    return accepted;
  };
  try {
    const result = await recovery.retry(
      sendAttempt,
      // A fresh Stop can recover one conflict through the original receipt.
      // An explicit recovery already checked it and must not replay in a loop.
      (error) => cancel !== undefined && retryResponseControl(error, !options.lookupReceipt),
      (retryAt) => {
        if (busy) observe?.({ phase: 'waiting-to-retry', retryAt });
      },
    );
    observe?.();
    return result;
  } catch (error) {
    const failure = signal.aborted ? signal.reason : error;
    // The action owner must close the view before React rereads an invalidated journal.
    if (isIdentityChanged(failure)) throw error;
    if (!lookupReceipt && body.command.type === 'steer') {
      if (retainsControl(session, intent)) session.journal.refusedControl(intent.key);
      if (error instanceof FundingDispatchDenied) throw error;
      throw new SteeringNotSubmittedError(error);
    }
    if (busy && !(failure instanceof ApiError && [401, 403].includes(failure.status))) {
      observe?.({ phase: 'needs-recovery', automaticRetryEnded: true }, failure);
    } else observe?.();
    throw error;
  }
}
