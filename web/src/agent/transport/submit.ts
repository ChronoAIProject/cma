import {
  ApiError,
  SandboxFundingError,
  isCreditStopRefusal,
  ProtocolError,
  type Cma,
  type V2ResponseReceipt,
  type AnswerContext,
} from '@cma/client';
import { isModelBudgetRefusal, rateLimitMessage } from '../../vocabulary/limits';
import type { AgentTransportJournal } from './journal';
import type { InputRecord } from './journalRecord';
import { responseBody, sameInput, unsupportedTurnCondition } from './inputRefusal';
import { inputRefusalRecoveryEnabled } from './recoveryConfig';
import { transientRequestFailure, type RequestRecovery } from './requestRecovery';

export function inputRateLimited(journal: AgentTransportJournal): string {
  return rateLimitMessage(inputRetryAt(journal));
}

type RecoveredInputReceipt = V2ResponseReceipt & { readonly executionObserved?: true };

interface SubmissionOptions {
  readonly answerContext?: AnswerContext;
  readonly afterTurnSequence?: number;
  readonly signal?: AbortSignal;
  readonly authorize?: () => Promise<void>;
  readonly canRetryAborted?: () => boolean;
  readonly recovery?: RequestRecovery;
  readonly onAccepted: (receipt: V2ResponseReceipt) => void;
  readonly onRetained?: (key: string) => void;
  readonly onDispatch?: () => void;
  /** Correlation only; identity and journal acceptance still follow separately. */
  readonly onReceiptObserved?: (receipt: V2ResponseReceipt) => void;
}

/** Input transport only. Rich Agent replay independently owns rendered output. */
export function submitAgentInput(
  sdk: Cma,
  journal: AgentTransportJournal,
  input: string,
  options: SubmissionOptions,
): Promise<'refused' | void> {
  options.signal?.throwIfAborted();
  const recovering = journal.read()?.state === 'pending';
  if (!recovering && inputRetryAt(journal) !== undefined) return Promise.resolve('refused');
  const retained = journal.retain(input, options.answerContext, options.afterTurnSequence);
  options.onRetained?.(retained.key);
  if (recovering) {
    return recoverAgentInput(sdk, journal, options, false).then((confirmed) => {
      if (!confirmed) throw unconfirmedInput();
      if (confirmed === 'refused') return confirmed;
    });
  }
  return submit(sdk, journal, retained, options);
}

/** Explicit recovery never changes a pending key/body or silently switches to v1. */
export async function recoverAgentInput(
  sdk: Cma,
  journal: AgentTransportJournal,
  options: SubmissionOptions,
  explicit = true,
): Promise<boolean | 'refused'> {
  options.signal?.throwIfAborted();
  const retained = journal.read();
  if (retained === null) return false;
  if (retained.state === 'accepted') {
    options.onAccepted(retained.receipt);
    return true;
  }
  const lookup = () =>
    reconcileInput(
      sdk,
      journal,
      retained,
      options,
      async (receipt) => {
        await options.authorize?.();
        options.signal?.throwIfAborted();
        acceptInput(journal, retained, receipt);
        options.onAccepted({ commandId: receipt.commandId, responseId: receipt.responseId });
      },
      explicit,
    );
  return options.recovery ? options.recovery.retry(lookup) : lookup();
}

export function inputRetryAt(journal: AgentTransportJournal): number | undefined {
  return journal.inputRefusal.retryAt();
}

function requireRetained(journal: AgentTransportJournal, input: InputRecord) {
  if (!sameInput(journal.read(), input)) {
    throw new Error('The retained input changed while its receipt was being recovered.');
  }
}

function acceptInput(
  journal: AgentTransportJournal,
  input: InputRecord,
  { commandId, responseId, executionObserved }: RecoveredInputReceipt,
) {
  requireRetained(journal, input);
  journal.accepted(input.key, { commandId, responseId });
  if (executionObserved) {
    try {
      journal.queuedInputs.remember([{ commandId, responseId, delivered: true }]);
    } catch {
      // The accepted receipt still prevents resubmission if queue storage is unavailable.
    }
  }
  journal.inputRefusal.clear(input);
}

async function reconcileInput(
  sdk: Cma,
  journal: AgentTransportJournal,
  input: InputRecord,
  options: SubmissionOptions,
  confirm: (receipt: RecoveredInputReceipt) => Promise<void>,
  explicit = false,
): Promise<boolean | 'refused'> {
  const canRelease = inputRefusalRecoveryEnabled && journal.inputRefusal.matches(input);
  const canRetry =
    explicit && journal.inputRefusal.canRetryAborted(input) && inputRetryAt(journal) === undefined;
  const receipt = await findReceipt(
    sdk,
    journal,
    input,
    options.signal,
    options.recovery?.timeoutMs,
    canRelease || canRetry,
  );
  if (receipt) {
    await confirm(receipt);
    return true;
  }
  if (receipt !== null || (!canRelease && !canRetry)) return false;

  await options.authorize?.();
  options.signal?.throwIfAborted();
  if (canRetry && options.canRetryAborted?.() === false) return false;
  if (canRetry && journal.inputRefusal.consumeAborted(input)) {
    const result = await submit(sdk, journal, input, options);
    return result === 'refused' ? result : journal.read()?.state === 'accepted';
  }
  if (!canRelease || !journal.inputRefusal.matches(input)) return false;
  journal.refused(input.key);
  journal.inputRefusal.clear(input);
  return 'refused';
}

async function findReceipt(
  sdk: Cma,
  journal: AgentTransportJournal,
  input: InputRecord,
  signal?: AbortSignal,
  timeoutMs?: number,
  requireJson?: boolean,
): Promise<RecoveredInputReceipt | null | undefined> {
  requireRetained(journal, input);
  const status = await sdk.responsesV2
    .findAgentInputReceipt(journal.agentId, responseBody(input), {
      idempotencyKey: input.key,
      signal,
      timeoutMs: timeoutMs ?? 5000,
      ...(requireJson ? { requireJson } : {}),
    })
    .catch((error: unknown) => {
      // An older replica cannot establish whether another replica accepted this input.
      if (input.afterTurnSequence !== undefined && unsupportedTurnCondition(error))
        throw unconfirmedInput();
      throw error;
    });
  if (status === null) return null;
  const receipt = status?.receipt;
  return receipt?.response_id
    ? {
        responseId: receipt.response_id,
        commandId: receipt.command_id,
        ...(status.delivery === 'execution_observed' && status.turn_sequence !== null
          ? { executionObserved: true }
          : {}),
      }
    : undefined;
}

function unconfirmedInput(): Error {
  return new Error(
    'The original message is still awaiting confirmation. Check the pending request again.',
  );
}

async function submit(
  sdk: Cma,
  journal: AgentTransportJournal,
  input: InputRecord,
  options: SubmissionOptions,
): Promise<'refused' | void> {
  let knownReceipt: V2ResponseReceipt | undefined;
  let uncertainAdmission = false;
  const confirm = async (receipt: RecoveredInputReceipt) => {
    await options.authorize?.();
    options.signal?.throwIfAborted();
    try {
      acceptInput(journal, input, receipt);
      options.onAccepted({ commandId: receipt.commandId, responseId: receipt.responseId });
    } catch (cause) {
      throw new ProtocolError('Responses consumer did not acknowledge its receipt', { cause });
    }
  };
  try {
    const lookup = async () => {
      await options.authorize?.();
      options.signal?.throwIfAborted();
      const result = await reconcileInput(sdk, journal, input, options, confirm);
      if (!result) throw unconfirmedInput();
      if (result === 'refused') return result;
    };
    const attemptRequest = async (retry: number) => {
      if (retry > 0) return knownReceipt ? confirm(knownReceipt) : lookup();
      try {
        options.signal?.throwIfAborted();
        options.onDispatch?.();
        knownReceipt = await sdk.responsesV2.submitAgentInput(
          journal.agentId,
          responseBody(input),
          {
            idempotencyKey: input.key,
            signal: options.signal,
            timeoutMs: options.recovery?.timeoutMs,
          },
        );
      } catch (error) {
        options.signal?.throwIfAborted();
        // Any retry now looks up this key. Failures after dispatch cannot release custody.
        uncertainAdmission =
          transientRequestFailure(error) ||
          (error instanceof ApiError &&
            error.status === 409 &&
            error.code === 'agent_command_admission_conflict');
        if (
          error instanceof ApiError &&
          (error.status === 409 || error.status === 503) &&
          error.code === 'agent_command_admission_aborted'
        ) {
          journal.inputRefusal.rememberAborted(input);
        }
        if (
          error instanceof ApiError &&
          error.status === 429 &&
          (error.code === 'rate_limited' || error.code === 'agent_command_queue_full')
        ) {
          if (inputRefusalRecoveryEnabled && error.code === 'rate_limited') {
            if (journal.inputRefusal.remember(input, error.retryAfterMs)) return lookup();
          } else {
            // Never release the draft automatically. Allow explicit, same-key retry after lookup.
            journal.inputRefusal.rememberAborted(input, error.retryAfterMs);
          }
        }
        throw error;
      }
      try {
        options.onReceiptObserved?.(knownReceipt);
      } catch (cause) {
        throw new ProtocolError('Responses consumer did not acknowledge its receipt', { cause });
      }
      await confirm(knownReceipt);
    };
    return options.recovery
      ? await options.recovery.retry(attemptRequest)
      : await attemptRequest(0);
  } catch (error) {
    if (
      !knownReceipt &&
      !uncertainAdmission &&
      error instanceof ApiError &&
      ((error.status === 422 &&
        (['invalid_response_input', 'invalid_answer_context'].includes(error.code ?? '') ||
          (input.answerContext !== undefined && error.code === 'responses_field_unsupported') ||
          (input.afterTurnSequence !== undefined && unsupportedTurnCondition(error)))) ||
        (error.status === 409 && error.code === 'agent_command_not_admissible') ||
        isModelBudgetRefusal(error) ||
        isCreditStopRefusal(error) ||
        error instanceof SandboxFundingError)
    )
      journal.refused(input.key);
    throw error;
  }
}
