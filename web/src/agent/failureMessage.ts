import { modelLimitMessage } from '../vocabulary/limits';
import { defineVocabulary } from '../vocabulary/catalog';

type FailureCategory =
  | 'provider_turn_failed'
  | 'upstream_unavailable'
  | 'upstream_timeout'
  | 'insufficient_credits'
  | 'owner_budget_exhausted'
  | 'turn_budget_exhausted'
  | 'platform_budget_exhausted'
  | 'budget_unavailable'
  | 'permission_denied'
  | 'agent_log_capacity_exceeded'
  | 'agent_turn_timeout'
  | 'approval_timeout'
  | 'approval_denied'
  | 'approval_expired'
  | 'approval_wait_disconnected';

export const turnFailureCategory = defineVocabulary(
  {
    provider_turn_failed: 'Provider reported a Turn error',
    upstream_unavailable: 'Upstream service unavailable',
    upstream_timeout: 'Upstream request timed out',
    insufficient_credits: 'Insufficient model credits',
    owner_budget_exhausted: 'Owner spending limit reached',
    turn_budget_exhausted: 'Turn spending limit reached',
    platform_budget_exhausted: 'Platform spending limit reached',
    budget_unavailable: 'Budget status unavailable',
    permission_denied: 'Permission denied',
    agent_log_capacity_exceeded: 'Conversation storage limit reached',
    agent_turn_timeout: 'Turn timed out',
    approval_timeout: 'Approval wait timed out',
    approval_denied: 'Approval denied',
    approval_expired: 'Approval request expired',
    approval_wait_disconnected: 'Approval request disconnected',
  } satisfies Record<FailureCategory, string>,
  'Unknown failure category',
);

export interface FailureMessage {
  readonly detail: string;
  readonly nextStep: string;
  readonly url?: string;
  readonly technicalDetails?: {
    readonly category: FailureCategory;
    readonly httpStatus?: 402 | 503 | 524;
  };
}

const nextStep =
  'A new message continues this Agent conversation; it does not automatically replay the failed run. Repeating a task may repeat effects that already occurred.';

// Only normalized classes select copy. Upstream bodies are never presentation data,
// even when they contain a recognizable status or appear to be plain text.
export function failureMessage(
  category: unknown,
  modelCreditsManagementUrl?: string,
): FailureMessage {
  switch (category) {
    case 'agent_turn_timeout':
      return {
        detail: 'This turn reached its time limit and has ended.',
        nextStep,
        technicalDetails: { category },
      };
    case 'approval_timeout':
      return {
        detail: 'The approval wait timed out. This turn has ended.',
        nextStep,
        technicalDetails: { category },
      };
    case 'approval_denied':
      return {
        detail: 'Approval was denied. This turn has ended.',
        nextStep,
        technicalDetails: { category },
      };
    case 'approval_expired':
      return {
        detail: 'The approval request expired. This turn has ended.',
        nextStep,
        technicalDetails: { category },
      };
    case 'approval_wait_disconnected':
      return {
        detail: 'The approval request disconnected and could not continue. This turn has ended.',
        nextStep,
        technicalDetails: { category },
      };
    case 'provider_turn_failed':
      return {
        detail:
          'The provider reported an error while processing this Turn. The underlying cause is unknown. Review the conversation and saved files before sending a new message to continue.',
        nextStep,
        technicalDetails: { category },
      };
    case 'upstream_unavailable':
      return {
        detail:
          'The Agent run failed because the upstream service is temporarily unavailable (503). Task effects may be incomplete. Review the conversation before sending another message.',
        nextStep,
        technicalDetails: { category, httpStatus: 503 },
      };
    case 'upstream_timeout':
      return {
        detail:
          'The Agent run failed because the upstream request timed out (524). Task effects may be incomplete. Review the conversation before sending another message.',
        nextStep,
        technicalDetails: { category, httpStatus: 524 },
      };
    case 'owner_budget_exhausted':
    case 'turn_budget_exhausted':
    case 'platform_budget_exhausted':
    case 'budget_unavailable':
      return {
        detail: `This turn has ended. ${modelLimitMessage(category)}`,
        nextStep,
        technicalDetails: { category, httpStatus: 402 },
      };
    case 'insufficient_credits':
      return {
        detail:
          'The Agent turn ended because the model billing account has insufficient credits (402). Earlier work may have produced results. Review the conversation and check credits in NyxID for the account used by this Agent. Ask the Sandbox owner for help if needed. Send a new message once credits are available.',
        nextStep,
        url: modelCreditsManagementUrl,
        technicalDetails: { category, httpStatus: 402 },
      };
    case 'permission_denied':
      return {
        detail:
          'The Agent run failed because permission was denied. Review the required access with the Sandbox owner and check the conversation before sending another message.',
        nextStep,
        technicalDetails: { category },
      };
    case 'agent_log_capacity_exceeded':
      return {
        detail:
          'The Agent run failed because its conversation history reached a storage limit. Any available retained partial output remains with this turn. Review the conversation before sending another message.',
        nextStep,
        technicalDetails: { category },
      };
    default:
      return {
        detail:
          'The Agent run failed. Its delivery or task effects may be incomplete. Review the conversation before sending another message.',
        nextStep,
      };
  }
}
