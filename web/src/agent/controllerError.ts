import type { AgentController, AgentResourceState } from './controllerTypes';
import { transientReadFailure } from './loadAgent';
import { ApiError, SandboxFundingError } from '@cma/client';
import { IdentityChangedError, isIdentityChanged } from './transport/identity';
import { unsupportedTurnCondition } from './transport/inputRefusal';
import { isInterruptionRefusal } from './transport/interruption';
import { approvalBaselineMessage } from './transport/approvalBaseline';
import { isModelBudgetRefusal, limitMessage } from '../vocabulary/limits';
import { readableError } from '../vocabulary/errors';
import { WorkspaceReadUnavailable } from '../api/rest/workspaceRead';
import type { LiveAgentSnapshot, StreamView } from './live';
import { currentAgentStatus } from './status';
import {
  RESTART_AVAILABLE_MESSAGE,
  STOPPED_AGENT_MESSAGE,
  STOP_RESPONSE_GUIDANCE,
} from './stopAgentCopy';

export const WORKSPACE_READ_RECONNECTING =
  'Workspace status is temporarily unavailable (HTTP 503). Reconnecting.';

export const MESSAGE_NOT_SENT = 'Your message wasn’t sent. Please try again.';

const expiredSignIn = 'Your sign-in has expired. Reload the page to sign in again.';
const deniedAccess = 'You do not have access to this Agent.';

export function isAgentAccessIssue(message: string | undefined) {
  return message === expiredSignIn || message === deniedAccess;
}

export function agentReadyIssue(
  state: Extract<AgentResourceState, { status: 'ready' }>,
  control: {
    readonly pendingInterruption?: boolean;
    readonly actionError?: string;
  },
  issues: readonly (string | undefined)[],
) {
  if (state.workspaceUnavailable) return WORKSPACE_READ_RECONNECTING;
  return (
    issues.find((issue) => issue !== undefined) ??
    (control.pendingInterruption ? undefined : control.actionError)
  );
}

function agentDetailReadMessage(error: unknown): string | undefined {
  const access = accessIssue(error);
  if (access) return access;
  if (error instanceof ApiError && error.status === 404)
    return 'This Agent is no longer available. Return to Agents to select another.';
  if (
    error instanceof WorkspaceReadUnavailable ||
    isIdentityChanged(error) ||
    approvalBaselineMessage(error) !== undefined ||
    (typeof error === 'object' && error !== null && 'name' in error && error.name === 'AbortError')
  )
    return errorMessage(error);
}

export function agentReadFailure(
  error: unknown,
  retryAt?: number,
): Extract<AgentResourceState, { status: 'error' }> {
  return {
    status: 'error',
    message: agentDetailReadMessage(error),
    ...(error instanceof WorkspaceReadUnavailable ? { workspaceUnavailable: true } : {}),
    ...(retryAt === undefined ? {} : { retryAt }),
  };
}

function agentHistoryIssue(
  state: Extract<AgentResourceState, { status: 'ready' }>,
): string | undefined {
  if (state.historyLoading) return 'Loading conversation activity.';
  if (state.historyUnavailable) return 'Earlier activity could not be loaded. Retrying…';
}

function accessIssue(error: unknown): string | undefined {
  if (!(error instanceof ApiError)) return;
  if (error.status === 401) return expiredSignIn;
  if (error.status === 403) return deniedAccess;
}

/** The server explains these to a program. A person needs to know what to do with the message. */
const messageProblems: Readonly<Record<string, string>> = {
  invalid_response_input:
    'The Agent can’t take this message. It may be too long. Change it, then send it again.',
  agent_command_not_admissible:
    'The Agent didn’t take this message. Check its status and the conversation, then try again.',
  agent_command_admission_conflict: 'The Agent changed while your message was on its way.',
  agent_command_key_conflict:
    'CMA may already have received this message. Check the conversation before you send it again.',
  response_not_found: 'You can’t reach this Agent right now. Check your access, then try again.',
};

/** Only for a message. Stop, approvals and the live updates can get the same codes. */
export function messageError(error: unknown): string {
  const problem = error instanceof ApiError ? messageProblems[error.code ?? ''] : undefined;
  return problem ?? errorMessage(error);
}

export function errorMessage(error: unknown): string {
  if (error instanceof SandboxFundingError) return 'The Agent operation did not complete.';
  const approval = approvalBaselineMessage(error);
  if (approval !== undefined) return approval;
  if (isIdentityChanged(error)) return new IdentityChangedError().message;
  const access = accessIssue(error);
  if (access) return access;
  if (error instanceof ApiError && error.code === 'response_control_conflict')
    return 'We couldn’t confirm the action. Please try again.';
  if (error instanceof ApiError && error.code === 'capability_unsupported')
    return 'This Agent can’t interrupt the current task. You can queue your message instead.';
  if (
    error instanceof ApiError &&
    ['invalid_interrupt_request', 'response_interrupt_not_admitted'].includes(error.code ?? '')
  )
    return MESSAGE_NOT_SENT;
  if (
    error instanceof ApiError &&
    ['invalid_control_request', 'response_control_not_admitted'].includes(error.code ?? '')
  )
    return 'The action didn’t go through. Please try again.';
  if (error instanceof WorkspaceReadUnavailable) return `${error.message} Check again shortly.`;
  if (error instanceof ApiError && error.code === 'sandbox_checkpoint_in_progress')
    return 'Progress is being saved. Your input was not accepted. Try again after saving finishes.';
  if (unsupportedTurnCondition(error))
    return 'This server cannot check the previous turn. Your message is still a draft.';
  const limit = error instanceof ApiError ? limitMessage(error) : undefined;
  return limit ?? readableError(error, 'The Agent operation did not complete.');
}

export function isLegacySuggestionRefusal(error: unknown): error is ApiError {
  return (
    error instanceof ApiError &&
    ((error.status === 422 &&
      ['invalid_run_request', 'invalid_answer_context'].includes(error.code ?? '')) ||
      (error.status === 409 && error.code === 'agent_not_ready') ||
      isModelBudgetRefusal(error) ||
      error instanceof SandboxFundingError)
  );
}

export function isV2InputRefusal(error: unknown, mode: 'send' | 'steer' | 'interrupt'): boolean {
  if (error instanceof SandboxFundingError) return mode === 'send';
  if (mode === 'send' && unsupportedTurnCondition(error)) return true;
  if (mode === 'interrupt' && isInterruptionRefusal(error)) return true;
  return (
    error instanceof ApiError &&
    ((error.status === 422 &&
      ['invalid_response_input', 'invalid_answer_context', 'invalid_control_request'].includes(
        error.code ?? '',
      )) ||
      (error.status === 409 &&
        ['response_control_not_admitted', 'agent_command_not_admissible'].includes(
          error.code ?? '',
        )) ||
      isModelBudgetRefusal(error))
  );
}

export function stoppedInputMessage(
  error: unknown,
  current: AgentResourceState,
  agentId: string,
): string | undefined {
  if (
    error instanceof ApiError &&
    error.status === 409 &&
    (error.code === 'agent_not_ready' || error.code === 'agent_command_not_admissible') &&
    current.status === 'ready' &&
    current.detail.id === agentId &&
    currentAgentStatus(current.detail, current.conversation) === 'stopped'
  )
    return current.detail.restartAvailable
      ? RESTART_AVAILABLE_MESSAGE
      : `${STOPPED_AGENT_MESSAGE} ${STOP_RESPONSE_GUIDANCE}`;
}

/** A transient projection failure must not cancel an already admitted send. */
export function retainHistoryOnFailure(
  error: unknown,
  current: AgentResourceState,
  agentId: string,
): AgentResourceState | undefined {
  return transientReadFailure(error) && current.status === 'ready' && current.detail.id === agentId
    ? {
        ...current,
        historyLoading: false,
        historyUnavailable: true,
        ...(error instanceof WorkspaceReadUnavailable ? { workspaceUnavailable: true } : {}),
      }
    : undefined;
}

/** What a person reads about the stream while it does not bring anything. */
export function streamNotice({ state, refusal }: StreamView): string | undefined {
  if (state === 'lost') return 'Live updates are reconnecting. Recorded activity is retained.';
  if (state === 'ended') return `Live Agent updates are unavailable. ${errorMessage(refusal)}`;
}

/** What a person reads about the last accepted action. Stop has a state of its own. */
export function actionNotice(problem: LiveAgentSnapshot['actionProblem']): string | undefined {
  switch (problem) {
    case undefined:
      return undefined;
    case 'failed':
      return 'The Agent couldn’t complete this action. Please try again.';
    case 'unreadable':
      return 'We couldn’t check this action. Reload the conversation to try again.';
    case 'only-message-kept':
      return 'The current task could not be stopped. Your new message is saved.';
    default:
      return problem satisfies never;
  }
}

export function agentReadRetryAt(state: AgentResourceState): number {
  return state.status === 'error'
    ? (state.retryAt ?? 0)
    : state.status === 'ready'
      ? (state.historyRetryAt ?? 0)
      : 0;
}

export function ownerAgentIssue(
  state: Extract<AgentResourceState, { status: 'ready' }>,
  controller: AgentController,
  historyIncomplete: boolean,
  connectionError: string | undefined,
  gateError: string | undefined,
) {
  const historyIssue = agentHistoryIssue(state);
  const streamIssue = state.detail.status === 'failed' ? undefined : controller.streamError;
  const recoveryNotice =
    historyIncomplete || state.workspaceUnavailable || streamIssue !== undefined;
  const issue = agentReadyIssue(state, controller, [
    streamIssue,
    historyIssue,
    connectionError,
    gateError,
  ]);
  const historyRetry = !state.historyLoading && issue === historyIssue ? historyIssue : undefined;
  return { issue, recoveryNotice, historyIssue, historyRetry };
}
