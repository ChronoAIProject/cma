import { SandboxFundingError } from '@cma/client';
import type { SandboxFunding } from '../data/sandboxStanding';

export function fundingRefusal(status: 402 | 503 = 402) {
  const problem =
    status === 402
      ? ({
          type: 'invalid_request_error',
          code: 'sandbox_funding_restricted',
          reason_code: 'buffer_exceeded',
          retryable: false,
          account_ref: 'account-owner-a',
          standing_revision: '43',
          top_up_url: 'https://identity.example/billing/top-up',
        } as const)
      : ({
          type: 'server_error',
          code: 'sandbox_funding_unavailable',
          reason_code: 'funding_unavailable',
          retryable: true,
          account_ref: null,
          standing_revision: null,
          top_up_url: null,
        } as const);
  return new SandboxFundingError(
    status,
    { ...problem, message: 'Refused.', param: null },
    undefined,
  );
}

const subjectScope = { scopeId: 'owner-a' };

export function fundingState(kind: 'off' | 'eligible' | 'restricted'): SandboxFunding {
  return {
    scope: subjectScope,
    standing: undefined,
    previous: undefined,
    enabled: kind !== 'off',
    hasCurrentLease: kind !== 'off',
    blocked: kind === 'restricted',
    canSpend: () => kind !== 'restricted',
    canFollowReturn: () => false,
    checking: false,
    unavailable: false,
    recheck: async () => undefined,
    reportRefusal: () => {},
  };
}
