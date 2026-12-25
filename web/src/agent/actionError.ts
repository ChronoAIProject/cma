import { SandboxFundingError } from '@cma/client';
import { useCallback } from 'react';
import type { AgentActionOptions } from './actionOptions';
import { isAgentAccessIssue } from './controllerError';

export function useActionFailureReporter({
  onIdentityChange,
  errorMessage,
  setActionError,
  ownsAction,
  reportFundingRefusal,
}: Pick<AgentActionOptions, 'onIdentityChange' | 'errorMessage' | 'setActionError'> & {
  readonly ownsAction: () => boolean;
  readonly reportFundingRefusal: ((error: SandboxFundingError) => void) | undefined;
}) {
  return useCallback(
    (error: unknown, signal: AbortSignal, explained = false) => {
      if (signal.aborted || !ownsAction() || onIdentityChange(error)) return;
      if (error instanceof SandboxFundingError) reportFundingRefusal?.(error);
      const message = errorMessage(error);
      // Lost access ends every other explanation.
      if (!explained || isAgentAccessIssue(message)) setActionError(message);
    },
    [onIdentityChange, errorMessage, setActionError, ownsAction, reportFundingRefusal],
  );
}
