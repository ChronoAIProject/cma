import { FundingDispatchDenied } from '../../data/fundingDispatchDenied';
import { ApiError, type V2ResponseControlCommand, type V2ResponseControl } from '@cma/client';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import type { ControlRecord } from './controlRecord';
import type { RequestRecovery } from './requestRecovery';
import { isIdentityChanged } from './identity';
import { readWithIdentity } from './privateRead';
import { stopRecoveryIsReadOnly } from './journal';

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
): Promise<V2ResponseControl | undefined> {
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
): Promise<V2ResponseControl | undefined> {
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
  const saved = session.journal.readStopRecovery(intent);
  if (saved?.phase === 'refused') return replaceRefusedStop(session, intent, recovery);
  if (saved?.phase === 'conflict' || saved?.phase === 'retry' || stopRecoveryIsReadOnly(saved))
    return recoverStopConflict(session, intent, recovery);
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
    if (isPendingStopConflict(session, intent, error))
      return recoverStopConflict(session, intent, recovery);
    if (allowRevisionRetry && !recovery.retried && controlNotAdmitted(error)) {
      if (command.type === 'cancel') return replaceRefusedStop(session, intent, recovery);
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

/** Reopening a view may confirm its saved Stop, but must never submit one. */
export async function checkRestoredStop(
  session: AgentV2Session,
  intent: ControlRecord,
  signal: AbortSignal,
) {
  if (intent.body.command.type !== 'cancel' || intent.commandId !== null) return;
  await session.authorizeCancel(signal);
  if (
    !retainsControl(session, intent) ||
    session.journal.readStopRecovery(intent)?.phase === 'refused'
  )
    return;
  const accepted = await lookupStopReceipt(session, intent, { signal, timeoutMs: 5000 });
  if (!accepted && session.journal.readStopRecovery(intent)?.phase !== 'sending') return;
  await session.authorizeCancel(signal);
  if (!retainsControl(session, intent)) return;
  if (accepted) session.journal.acceptedControl(intent.key, accepted.control.receipt.command_id);
  else session.journal.advanceStopRecovery(intent, 'retry');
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
      if (intent?.commandId !== null) return;
      const saved = session.journal.readStopRecovery(intent);
      if (saved?.phase === 'refused') {
        await replaceRefusedStop(session, intent, recovery);
        return;
      }
      if (
        saved?.phase === 'conflict' ||
        saved?.phase === 'retry' ||
        stopRecoveryIsReadOnly(saved)
      ) {
        await recoverStopConflict(session, intent, recovery);
        return;
      }
      try {
        await send(session, intent, recovery, {
          lookupReceipt: true,
          clearDefinitiveRefusal: saved?.sourceCommandId === undefined,
          beforeFreshSubmit: requireFunding,
        });
      } catch (error) {
        if (isPendingStopConflict(session, intent, error))
          await recoverStopConflict(session, intent, recovery);
        else if (saved?.sourceCommandId !== undefined && controlNotAdmitted(error))
          await replaceRefusedStop(session, intent, recovery);
        else {
          if (isDefinitiveRefusal(error) && retainsControl(session, intent))
            session.journal.refusedControl(intent.key);
          throw error;
        }
      }
    },
    cancel,
  );
}

function isPendingStopConflict(session: AgentV2Session, intent: ControlRecord, error: unknown) {
  return (
    isControlConflict(error) &&
    retainsControl(session, intent) &&
    session.journal.readStopRecovery(intent)?.phase === 'conflict'
  );
}

async function observeOriginalStop(
  session: AgentV2Session,
  intent: ControlRecord,
  recovery: RequestRecovery,
  sourceCommandId: string | undefined,
) {
  const timeoutMs = recovery.timeoutMs ?? 5000;
  const observed = await readCancelControls(session, intent.responseId, recovery, timeoutMs);
  if (!retainsControl(session, intent)) return;
  if (
    !observed.target_active ||
    observed.target?.turn_sequence !== intent.body.turn_sequence ||
    (sourceCommandId !== undefined && observed.response.receipt.command_id !== sourceCommandId)
  ) {
    session.journal.updatePendingStop(intent.key, null);
    return;
  }
  return observed;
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

async function recoverStopConflict(
  session: AgentV2Session,
  intent: ControlRecord,
  recovery: RequestRecovery,
) {
  const { signal } = recovery;
  await session.authorizeCancel(signal);
  if (!retainsControl(session, intent)) return;
  const accepted = await lookupStopReceipt(session, intent, recovery);
  if (accepted) {
    await session.authorizeCancel(signal);
    if (!retainsControl(session, intent)) return;
    session.journal.acceptedControl(intent.key, accepted.control.receipt.command_id);
    return accepted;
  }
  const saved = session.journal.readStopRecovery(intent);
  const observed = await observeOriginalStop(session, intent, recovery, saved?.sourceCommandId);
  if (!observed) return;
  if (saved?.phase === 'sending') {
    session.journal.advanceStopRecovery(intent, 'retry');
    return;
  }
  if (stopRecoveryIsReadOnly(saved)) return;
  await requireOriginalStopAccess(session, observed.runtime_support.cancel, recovery);
  if (saved?.phase === 'retry')
    return send(session, intent, recovery, {
      lookupReceipt: false,
      singleAttempt: true,
      reconcileConflict: true,
    });

  // Lookup misses are inconclusive. Only the exact original POST can prove non-admission.
  try {
    return await send(session, intent, recovery, {
      lookupReceipt: false,
      clearDefinitiveRefusal: false,
      singleAttempt: true,
      reconcileConflict: true,
    });
  } catch (error) {
    if (!controlNotAdmitted(error)) {
      if (isDefinitiveRefusal(error) && retainsControl(session, intent))
        session.journal.refusedControl(intent.key);
      throw error;
    }
    return replaceRefusedStop(session, intent, recovery);
  }
}

async function replaceRefusedStop(
  session: AgentV2Session,
  intent: ControlRecord,
  recovery: RequestRecovery,
) {
  const saved = session.journal.readStopRecovery(intent);
  if (saved?.phase !== 'refused' || !retainsControl(session, intent)) return;
  const { sourceCommandId } = saved;
  const observed = await observeOriginalStop(session, intent, recovery, sourceCommandId);
  if (!observed) return;
  if (sourceCommandId === undefined) {
    session.journal.updatePendingStop(intent.key, null);
    return;
  }
  const revision = observed.agent_revision;
  if (revision <= intent.body.expected_agent_revision)
    throw new ApiError(
      409,
      'The action didn’t go through. Please try again.',
      'response_control_not_admitted',
    );
  await requireOriginalStopAccess(session, observed.runtime_support.cancel, recovery);
  if (!retainsControl(session, intent)) return;
  const next: ControlRecord = {
    key: retryKey(),
    responseId: intent.responseId,
    commandId: null,
    body: { ...intent.body, expected_agent_revision: revision },
  };
  // A second conflict belongs to the existing manual recovery, with the new key retained.
  if (session.journal.updatePendingStop(intent.key, next, sourceCommandId))
    return send(session, next, recovery, { lookupReceipt: false, singleAttempt: true });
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
    singleAttempt?: boolean;
    reconcileConflict?: boolean;
    beforeFreshSubmit?: () => void;
  },
) {
  const { signal } = recovery;
  const { body } = intent;
  const cancel = body.command.type === 'cancel';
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
    let stopDispatched = false;
    let finishStopDispatch: (() => void) | undefined;
    const beforeStopDispatch = () => {
      requireRetained();
      if (options.reconcileConflict)
        stopDispatched = session.journal.advanceStopRecovery(intent, 'reconciled');
      else {
        finishStopDispatch = session.journal.beginStopDispatch(intent);
        stopDispatched = finishStopDispatch !== undefined;
      }
      if (!stopDispatched)
        throw new Error('The retained control changed while its receipt was being recovered.');
    };
    if (accepted === undefined) {
      await authorizeRetained();
      if (busy) observe?.({ phase: 'retrying' });
      if (cancel && lookupReceipt) {
        accepted = await lookupStopReceipt(session, intent, recovery);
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
              timeoutMs: recovery.timeoutMs ?? (options.singleAttempt ? 5000 : undefined),
              beforeDispatch: cancel ? beforeStopDispatch : steer ? beforeDispatch : undefined,
            },
          );
        } catch (error) {
          finishStopDispatch?.();
          busy ||= observe !== undefined && busyResponseControl(error);
          if (stopDispatched) {
            if (controlNotAdmitted(error)) session.journal.advanceStopRecovery(intent, 'refused');
            else if (!options.reconcileConflict) {
              if (isControlConflict(error)) session.journal.advanceStopRecovery(intent, 'conflict');
              else if (!isDefinitiveRefusal(error))
                session.journal.advanceStopRecovery(intent, 'pending');
            }
          }
          // Generic conflicts can hide an already-admitted receipt behind a fresh
          // authority/revision fence, including browser transport retries. Only a
          // definitive no-admission code or invalid body permits replacement.
          if (options.clearDefinitiveRefusal !== false && isDefinitiveRefusal(error))
            session.journal.refusedControl(intent.key);
          throw error;
        }
        finishStopDispatch?.();
      }
    }
    await authorizeRetained();
    session.journal.acceptedControl(intent.key, accepted.control.receipt.command_id);
    // Admission or delivery does not end the displayed turn. Only durable replay does.
    return accepted;
  };
  try {
    const result = options.singleAttempt
      ? await sendAttempt()
      : await recovery.retry(
          sendAttempt,
          (error) => cancel && busyResponseControl(error),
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
