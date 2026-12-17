import { defineVocabulary } from '../vocabulary/catalog';
import { INSUFFICIENT_CREDITS_GUIDANCE } from '../vocabulary/limits';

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
    provider_turn_failed: 'Model service error',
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

const cards: Record<FailureCategory, { readonly heading: string; readonly detail: string }> = {
  provider_turn_failed: {
    heading: 'The model service reported an error',
    detail: 'The cause is unknown. Review saved work before sending another message.',
  },
  insufficient_credits: {
    heading: 'Not enough credits for this request',
    detail: INSUFFICIENT_CREDITS_GUIDANCE,
  },
  upstream_unavailable: {
    heading: 'Service temporarily unavailable',
    detail: 'Check what finished in the conversation before sending another message.',
  },
  upstream_timeout: {
    heading: 'Service request timed out',
    detail: 'Check what finished in the conversation before sending another message.',
  },
  owner_budget_exhausted: {
    heading: 'Daily model budget used',
    detail: 'Send a message when the account’s daily model budget is available again.',
  },
  turn_budget_exhausted: {
    heading: 'Turn budget reached',
    detail: 'Send a smaller request when model budget is available.',
  },
  platform_budget_exhausted: {
    heading: 'CMA model budget reached',
    detail: 'Send a message when CMA can accept new work again.',
  },
  budget_unavailable: {
    heading: 'Can’t check model budget',
    detail: 'Wait a moment, then send a new message.',
  },
  permission_denied: {
    heading: 'Permission denied',
    detail: 'Check the required access with the Sandbox owner before sending another message.',
  },
  agent_log_capacity_exceeded: {
    heading: 'Conversation storage limit reached',
    detail: 'Review any saved results here before starting a new task.',
  },
  agent_turn_timeout: {
    heading: 'Turn timed out',
    detail: 'Review what finished before sending another message.',
  },
  approval_timeout: {
    heading: 'Approval wait timed out',
    detail: 'Send a new message if you still need the action.',
  },
  approval_denied: {
    heading: 'Approval denied',
    detail: 'Send a revised request to continue.',
  },
  approval_expired: {
    heading: 'Approval request expired',
    detail: 'Send a new message if you still need the action.',
  },
  approval_wait_disconnected: {
    heading: 'Approval interrupted',
    detail: 'Send a new message if you still need the action.',
  },
};

export interface FailureMessage {
  readonly detail: string;
  readonly nextStep?: string;
  readonly technicalDetails?: {
    readonly category: FailureCategory;
  };
}

function isFailureCategory(value: unknown): value is FailureCategory {
  return typeof value === 'string' && Object.hasOwn(cards, value);
}

export function runFailureHeading(category: FailureCategory): string {
  return cards[category].heading;
}

// Arbitrary provider bodies can contain recognizable statuses without proving a failure class.
export function failureMessage(category: unknown): FailureMessage {
  if (isFailureCategory(category)) {
    return {
      detail: cards[category].detail,
      technicalDetails: { category },
    };
  }
  return {
    detail:
      'The Agent run failed. Its delivery or task effects may be incomplete. Review the conversation before sending another message.',
    nextStep:
      'A new message continues this Agent conversation; it does not automatically replay the failed run. Repeating a task may repeat effects that already occurred.',
  };
}
