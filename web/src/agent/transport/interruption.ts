import { isIdentityChanged } from './identity';
import { FundingDispatchDenied } from '../../data/fundingDispatchDenied';
import { ApiError } from '@cma/client';
import { isModelBudgetRefusal } from '../../vocabulary/limits';
import type { AgentResourceState } from '../controllerTypes';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import { observeCancelTarget, retryResponseControl } from './controls';
import type { InterruptionRecord } from './interruptionJournal';
import type { RequestRecovery } from './requestRecovery';

/** Local observation/retention failed before any interruption POST was attempted. */
export class InterruptionNotSubmittedError extends Error {
  constructor(cause: unknown) {
    super(cause instanceof Error ? cause.message : 'The interruption could not be submitted.', {
      cause,
    });
    this.name = 'InterruptionNotSubmittedError';
  }
}

/** Settings or connection checks can outlive the reply shown at click time. */
export function completedInterruptTarget(
  original: AgentResourceState,
  current: AgentResourceState,
): original is Extract<AgentResourceState, { status: 'ready' }> {
  if (
    original.status !== 'ready' ||
    current.status !== 'ready' ||
    !original.v2 ||
    current.v2 !== original.v2 ||
    current.detail.id !== original.detail.id ||
    current.conversation.agentIncarnation !== original.conversation.agentIncarnation
  )
    return false;
  const run = original.conversation.activeRunId;
  if (
    !run ||
    !original.conversation.responseBinding ||
    String(original.conversation.responseBinding.turnSequence) !== run ||
    current.conversation.activeRunId !== undefined ||
    current.conversation.latestTurnId !== run ||
    current.conversation.turnOutcomes?.[run] !== 'completed'
  )
    return false;
  const pending = current.v2.pending();
  return pending.input === undefined && !pending.control;
}

export function confirmOrdinaryInput(
  original: Extract<AgentResourceState, { status: 'ready' }>,
  current: AgentResourceState,
  onOrdinaryInput?: () => void,
) {
  const target = original.conversation.responseBinding;
  if (
    !target ||
    current.status !== 'ready' ||
    current.v2 !== original.v2 ||
    current.conversation.latestTurnId !== original.conversation.activeRunId
  )
    throw new InterruptionNotSubmittedError(
      new Error('The turn changed. Review the conversation before sending your draft.'),
    );
  onOrdinaryInput?.();
  return target.turnSequence;
}

export async function submitV2Interruption(
  session: AgentV2Session,
  target: ConversationState['responseBinding'],
  text: string,
  key: string,
  signal: AbortSignal,
  beforeFreshSubmit?: () => void,
) {
  return session.withRecovery(signal, (recovery) =>
    submitV2InterruptionAttempt(session, target, text, key, recovery, true, beforeFreshSubmit),
  );
}

/** Re-observe once when turn progress made the original revision stale. */
async function submitV2InterruptionAttempt(
  session: AgentV2Session,
  target: ConversationState['responseBinding'],
  text: string,
  key: string,
  recovery: RequestRecovery,
  allowRevisionRetry: boolean,
  beforeFreshSubmit?: () => void,
) {
  let submission;
  try {
    submission = await recovery.retry(() =>
      prepare(session, target, text, key, recovery, beforeFreshSubmit),
    );
  } catch (cause) {
    throw new InterruptionNotSubmittedError(cause);
  }
  if (submission === undefined) return undefined;
  const { intent } = submission;
  try {
    return await send(session, intent, recovery, submission.kind === 'fresh', beforeFreshSubmit);
  } catch (error) {
    if (error instanceof FundingDispatchDenied || error instanceof InterruptionNotSubmittedError)
      throw error;
    if (
      allowRevisionRetry &&
      error instanceof ApiError &&
      error.status === 409 &&
      error.code === 'response_interrupt_not_admitted'
    ) {
      session.journal.interruption.refused(intent.key);
      // A retained request can bypass the first-reply observation entirely.
      session.takeFirstReplyControls();
      return submitV2InterruptionAttempt(
        session,
        target,
        text,
        retryKey(),
        recovery,
        false,
        beforeFreshSubmit,
      );
    }
    if (isInterruptionRefusal(error)) session.journal.interruption.refused(intent.key);
    throw error;
  }
}

async function prepare(
  session: AgentV2Session,
  target: ConversationState['responseBinding'],
  text: string,
  key: string,
  recovery: RequestRecovery,
  beforeFreshSubmit?: () => void,
): Promise<
  { readonly kind: 'fresh' | 'retained'; readonly intent: InterruptionRecord } | undefined
> {
  requireNoOtherPendingInput(session);
  if (!target) throw new Error('This turn does not support response interruption.');
  const previous = session.journal.interruption.read();
  if (previous?.receipt === null) {
    if (
      previous.responseId !== target.responseId ||
      previous.body.turn_sequence !== target.turnSequence ||
      previous.body.text !== text
    )
      throw new Error('Recover your pending interruption before sending another input.');
    return { kind: 'retained', intent: previous };
  }
  const observed = await observeCancelTarget(session, target, recovery);
  if (
    observed.target?.response_id !== target.responseId ||
    observed.target.turn_sequence !== target.turnSequence
  )
    throw new Error(
      'The response target changed. Review the conversation before sending another input.',
    );
  // This read conclusively precedes any interruption intent or mutation. The
  // caller can submit ordinary input without ever retargeting cancellation.
  if (!observed.target_active) return undefined;
  if (!observed.runtime_support.cancel)
    throw new Error('This runtime does not support interrupting the current turn.');
  beforeFreshSubmit?.();
  return {
    kind: 'fresh',
    intent: {
      key,
      responseId: target.responseId,
      receipt: null,
      body: {
        turn_sequence: target.turnSequence,
        expected_agent_revision: observed.agent_revision,
        text,
      },
    },
  };
}

function requireNoOtherPendingInput(session: AgentV2Session) {
  if (
    session.journal.read()?.state === 'pending' ||
    session.journal.readControl()?.commandId === null
  )
    throw new Error('Recover your pending request before interrupting this turn.');
}

export async function recoverV2Interruption(
  session: AgentV2Session,
  signal: AbortSignal,
  requireFunding: () => void,
) {
  await session.withRecovery(signal, async (recovery) => {
    const intent = session.journal.interruption.read();
    if (intent?.receipt !== null) return;
    try {
      await send(session, intent, recovery, false, requireFunding);
    } catch (error) {
      if (isInterruptionRefusal(error)) session.journal.interruption.refused(intent.key);
      throw error;
    }
  });
}

function retryKey(): string {
  return typeof crypto.randomUUID === 'function'
    ? crypto.randomUUID()
    : `interrupt-retry-${String(Date.now())}-${String(Math.random()).slice(2)}`;
}

/** Only a definitive refusal of the pair can free the draft and its retained key. */
export function isInterruptionRefusal(error: unknown): boolean {
  return (
    error instanceof ApiError &&
    ((error.status === 409 && error.code === 'response_interrupt_not_admitted') ||
      (error.status === 422 &&
        ['invalid_interrupt_request', 'invalid_control_request', 'capability_unsupported'].includes(
          error.code ?? '',
        )) ||
      isModelBudgetRefusal(error))
  );
}

async function send(
  session: AgentV2Session,
  intent: InterruptionRecord,
  recovery: RequestRecovery,
  fresh: boolean,
  requireFunding?: () => void,
) {
  const { signal } = recovery;
  let dispatched = false;
  const requireRetained = () => {
    const saved = session.journal.interruption.read();
    if (
      saved?.key !== intent.key ||
      saved.responseId !== intent.responseId ||
      JSON.stringify(saved.body) !== JSON.stringify(intent.body)
    )
      throw new Error('The pending interruption changed while checking its receipt.');
  };
  const authorize = async () => {
    await session.authorizeCancel(signal);
    recovery.checkDeadline();
    if (!fresh || dispatched) requireRetained();
  };
  // A conflict can follow a committed pair. Only replay the original request
  // until the server confirms that neither command was admitted.
  const dispatch = async () => {
    await authorize();
    return session.responses.interruptWithInput(
      session.journal.agentId,
      intent.responseId,
      intent.body,
      {
        idempotencyKey: intent.key,
        signal,
        timeoutMs: recovery.timeoutMs,
        beforeDispatch: () => {
          if (!fresh || dispatched) requireRetained();
          session.journal.recordSpendingDispatch('interrupt', intent.key, () => {
            requireFunding?.();
            if (fresh && !dispatched) {
              requireNoOtherPendingInput(session);
              const retained = session.journal.interruption.retain(intent);
              if (retained.key !== intent.key)
                throw new Error('Recover your pending interruption before sending another input.');
            }
          });
          dispatched = true;
        },
      },
    );
  };
  const result = await recovery.retry(dispatch, retryResponseControl).catch((error: unknown) => {
    if (!fresh || dispatched || isIdentityChanged(error)) throw error;
    const retained = session.journal.interruption.read();
    if (retained?.key === intent.key && retained.receipt === null)
      session.journal.interruption.refused(intent.key);
    if (error instanceof FundingDispatchDenied) throw error;
    throw new InterruptionNotSubmittedError(error);
  });
  await recovery.retry(authorize);
  session.journal.interruption.accepted(intent.key, {
    controlId: result.control.receipt.command_id,
    commandId: result.response.receipt.command_id,
    responseId: result.response.receipt.response_id!,
  });
  session.recordAcceptedInput(
    {
      commandId: result.response.receipt.command_id,
      responseId: result.response.receipt.response_id!,
    },
    intent.body.text,
  );
  return result;
}
