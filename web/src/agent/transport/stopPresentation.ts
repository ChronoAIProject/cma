import { useEffect, useRef, useState } from 'react';

export const STOP_STATUS_DELAY_MS = 30_000;

export type StopDelivery = 'pending' | 'confirmed' | 'failed';
export type StopPresentation = ReturnType<typeof stopPresentation> & {
  readonly onCheckStatus: () => void;
};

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
