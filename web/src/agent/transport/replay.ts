import { rateLimitDelay } from './readRetry';
import { ApiError, type V2AgentStreamFrame, type ExternalApprovalProjection } from '@cma/client';
import { transientReadFailure } from '../loadAgent';
import type { AgentV2Session } from './client';
import { ReadinessWake } from '../readinessWait';
import { backgrounded, type StopObservation } from './stopObservation';
import { noteReplayWait, terminalFrameTiming } from './terminalTiming';

type StopReplayWake = Pick<StopObservation, 'subscribe' | 'takeIfCurrent'>;

function delay(ms: number, signal: AbortSignal, stop?: StopReplayWake): Promise<void> {
  return new Promise((resolve) => {
    const wake = () => {
      if (stop?.takeIfCurrent() !== undefined) finish();
    };
    const finish = () => {
      clearTimeout(timer);
      unsubscribe?.();
      document.removeEventListener('visibilitychange', wake);
      signal.removeEventListener('abort', finish);
      resolve();
    };
    const timer = setTimeout(finish, ms);
    const unsubscribe = stop?.subscribe(wake);
    if (stop) document.addEventListener('visibilitychange', wake);
    signal.addEventListener('abort', finish, { once: true });
    if (signal.aborted) finish();
    else wake();
  });
}

/** Reconnect read-only observation after a held lease closes; never resubmit input. */
export async function followV2Agent(
  v2: AgentV2Session,
  afterCursor: string,
  signal: AbortSignal,
  onEvent: (frame: V2AgentStreamFrame) => void,
  onFailure: (message?: string) => void,
  onExternalApprovalProjection?: (projection: ExternalApprovalProjection) => void,
  stop?: StopReplayWake,
): Promise<void> {
  let cursor = afterCursor;
  let retry = 250;
  let failures = 0;
  let generation = 0;
  let notice: ReturnType<typeof setTimeout> | undefined;
  const visibility = new ReadinessWake();
  let attempt: AbortController | undefined;
  const onVisibility = () => {
    if (backgrounded()) attempt?.abort();
  };
  document.addEventListener('visibilitychange', onVisibility);
  const reconnecting = () => {
    notice ??= setTimeout(() => {
      if (!signal.aborted)
        onFailure('Live updates are reconnecting. Recorded activity is retained.');
    }, 2500);
  };
  try {
    while (!signal.aborted) {
      let progressed = false;
      let failure: unknown;
      let graceful = false;
      let confirmTerminal: ReturnType<typeof terminalFrameTiming>;
      try {
        if (document.hidden) await visibility.wait(0, signal);
        signal.throwIfAborted();
        attempt = new AbortController();
        const observing = AbortSignal.any([signal, attempt.signal]);
        await v2.authorize(observing);
        generation += 1;
        await v2.events.events(v2.journal.agentId, {
          externalApprovals: true,
          onExternalApprovalProjection,
          afterCursor: cursor,
          messageBindings: true,
          toolOutput: true,
          toolExitCodes: true,
          retainedOutput: true,
          liveTimestamps: true,
          signal: observing,
          onEvent(frame) {
            observing.throwIfAborted();
            v2.journal.read();
            confirmTerminal = terminalFrameTiming(frame, generation);
            onEvent(frame);
            clearTimeout(notice);
            notice = undefined;
            onFailure(undefined);
          },
          onCursor(next) {
            confirmTerminal?.(next);
            confirmTerminal = undefined;
            progressed ||= next !== cursor;
            cursor = next;
          },
        });
        graceful = !observing.aborted;
        reconnecting();
      } catch (error) {
        if (signal.aborted) return;
        if (!attempt?.signal.aborted && !transientReadFailure(error)) throw error;
        failure = error;
        reconnecting();
      }
      failures = progressed ? 1 : failures + 1;
      retry = progressed ? 250 : Math.min(retry * 2, 10000);
      // Only a clean EOF leaves a delay that a Stop hint can shorten.
      const wait = rateLimitDelay(failure, retry * (0.5 + Math.random() * 0.5), failures);
      noteReplayWait(
        generation,
        graceful ? 'eof' : attempt?.signal.aborted ? 'aborted' : 'error',
        wait,
        failure instanceof ApiError ? failure.retryAfterMs : undefined,
      );
      await delay(wait, signal, graceful ? stop : undefined);
    }
  } finally {
    clearTimeout(notice);
    attempt?.abort();
    document.removeEventListener('visibilitychange', onVisibility);
  }
}
