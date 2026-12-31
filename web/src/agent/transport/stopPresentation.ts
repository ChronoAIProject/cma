import { useEffect, useRef, useState } from 'react';
import type { StopRetryPhase } from './stopRetryObservation';

export const STOP_STATUS_DELAY_MS = 30_000;

export type StopDelivery = 'pending' | 'confirmed' | 'failed';
export type StopPresentation = ReturnType<typeof stopPresentation> & {
  readonly onCheckStatus: () => void;
};
export type StopDisplay = StopPresentation | StopRetryPhase;

export function stopStatusText(stop: StopDisplay | undefined, activeConfirmed: boolean) {
  switch (stop?.phase) {
    case 'waiting-to-retry':
      return 'Stop is waiting to retry…';
    case 'retrying':
      return 'Retrying Stop…';
    case 'needs-recovery':
      return activeConfirmed
        ? 'The reply is still running.'
        : 'We couldn’t confirm the reply stopped.';
    case 'overdue':
      return 'Interruption is not confirmed yet.';
    case 'delivery-failed':
      return 'The Stop request could not be delivered.';
  }
}

export function stopNeedsAttention(stop: StopDisplay | undefined) {
  return (
    stop?.phase === 'needs-recovery' ||
    stop?.phase === 'overdue' ||
    stop?.phase === 'delivery-failed'
  );
}

const monotonicNow = () => performance.now();

export function stopPresentation(delivery: StopDelivery, overdue: boolean) {
  return {
    phase: delivery === 'failed' ? 'delivery-failed' : overdue ? 'overdue' : 'waiting',
    delivered: delivery === 'confirmed',
  } as const;
}

/** Keep the first observation through a full history refresh in this controller. */
export function useStopDeadline(target: string | undefined, now = monotonicNow) {
  const first = useRef<{ target: string; at: number }>(undefined);
  const [expired, setExpired] = useState<string>();
  useEffect(() => {
    if (target === undefined) return;
    if (first.current?.target !== target) first.current = { target, at: now() };
    const deadline = first.current.at + STOP_STATUS_DELAY_MS;
    const timer = setTimeout(() => setExpired(target), Math.max(0, deadline - now()));
    return () => clearTimeout(timer);
  }, [target, now]);
  return target !== undefined && expired === target;
}
