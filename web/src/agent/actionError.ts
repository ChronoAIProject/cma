import { SandboxFundingError } from '@cma/client';
import { useCallback, useLayoutEffect, useRef, useState, type SetStateAction } from 'react';
import type { AgentV2Session } from './transport/client';
import type { AgentActionOptions } from './actionOptions';
import { isAgentAccessIssue } from './controllerError';

export interface InputErrorOwner {
  readonly session: AgentV2Session;
  readonly key: string;
}

export type SetActionError = (
  message: SetStateAction<string | undefined>,
  input?: InputErrorOwner,
) => void;

interface ActionError {
  readonly revision: symbol;
  readonly message: string;
  readonly input?: InputErrorOwner;
}

function pendingOwner(input: InputErrorOwner | undefined) {
  try {
    const retained = input?.session.journal.read();
    return retained?.state === 'pending' && retained.key === input?.key ? input : undefined;
  } catch {
    return undefined;
  }
}

export function useAgentActionError() {
  const [error, setError] = useState<ActionError>();
  const latest = useRef(error);
  useLayoutEffect(() => {
    latest.current = error;
  }, [error]);
  const setActionError: SetActionError = useCallback((value, input) => {
    const owner = pendingOwner(input);
    const revision = Symbol();
    setError((current) => {
      const message = typeof value === 'function' ? value(current?.message) : value;
      return message === undefined ? undefined : { message, input: owner, revision };
    });
  }, []);
  const recoverInputError = useCallback((session: AgentV2Session, key: string) => {
    const expected = latest.current;
    return (outcome: 'accepted' | 'refused' = 'accepted') => {
      try {
        const retained = session.journal.read();
        if (
          outcome === 'refused'
            ? retained !== null
            : retained?.state !== 'accepted' || retained.key !== key
        )
          return;
      } catch {
        return;
      }
      setError((current) =>
        current?.revision === expected?.revision &&
        expected?.input?.session === session &&
        expected.input.key === key
          ? undefined
          : current,
      );
    };
  }, []);
  return [error?.message, setActionError, recoverInputError] as const;
}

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
