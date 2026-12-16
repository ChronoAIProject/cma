import { ApiError } from '@cma/client';
import type { SandboxDetail } from '../api/types';
import { currentSandboxReadVersion } from '../data/resourceAccess';
import type { PendingReadActivity, ReadResult } from '../data/readScheduler';
import { isV2InputRefusal } from './controllerError';

type ResponseIdentity = { readonly commandId: string; readonly responseId: string };
type PausedSendAttempt = {
  readonly settle: () => void;
  readonly identify: (receipt: ResponseIdentity) => void;
};
export type PausedSendDispatch = () => PausedSendAttempt | undefined;

export function trackPausedSend(start: PausedSendDispatch | undefined) {
  let attempt: PausedSendAttempt | undefined;
  return {
    dispatch: () => {
      attempt = start?.();
    },
    identify: (receipt: ResponseIdentity) => attempt?.identify(receipt),
    settle: () => attempt?.settle(),
    dispatched: () => attempt !== undefined,
  };
}

export function createPausedSendObservation<Scope extends object>(scope: Scope) {
  let active = false;
  let current:
    (PendingReadActivity & { readonly after: number; response?: ResponseIdentity }) | undefined;
  let terminal: ResponseIdentity | undefined;
  function settleTerminal() {
    if (
      current?.response &&
      terminal?.commandId === current.response.commandId &&
      terminal.responseId === current.response.responseId
    )
      current = undefined;
  }
  return {
    scope,
    activate() {
      active = true;
      return () => {
        active = false;
        current = undefined;
      };
    },
    activity() {
      if (current && performance.now() < current.expiresAt) return current;
    },
    dispatch(wake: () => void) {
      if (!active) return;
      const attempt: NonNullable<typeof current> = {
        after: currentSandboxReadVersion(),
        expiresAt: performance.now() + 30_000,
      };
      current = attempt;
      wake();
      return {
        settle: () => {
          if (current === attempt) current = undefined;
        },
        identify: (receipt: ResponseIdentity) => {
          if (current !== attempt) return;
          attempt.response = receipt;
          settleTerminal();
        },
      };
    },
    observe(sample: ReadResult<SandboxDetail>) {
      if (current && (sample.readVersion ?? 0) > current.after && sample.value.status !== 'paused')
        current = undefined;
    },
    observeTerminal(response: ResponseIdentity | undefined) {
      terminal = response;
      settleTerminal();
    },
  };
}

export function pausedSendRefused(error: unknown) {
  return (
    isV2InputRefusal(error, 'send') ||
    (error instanceof ApiError && [401, 403, 404, 410, 422].includes(error.status))
  );
}
