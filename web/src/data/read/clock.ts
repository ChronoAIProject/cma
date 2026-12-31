import { useCallback, useSyncExternalStore } from 'react';

/**
 * A moment on two clocks. People and servers can set the date back, and the steady
 * clock can stop while the computer sleeps, so the one that ran further counts.
 */
export interface Moment {
  readonly date: number;
  readonly steady: number;
}

export const now = (): Moment => ({ date: Date.now(), steady: performance.now() });

export const elapsed = (since: Moment) =>
  Math.max(Date.now() - since.date, performance.now() - since.steady);

/** Timers stop during sleep too. Looking at the clock this often notices it soon afterwards. */
const lookEvery = 5_000;

/** Whether less than `limit` milliseconds have passed. The component renders again when they have. */
export function useWithin(since: Moment | undefined, limit: number): boolean {
  const subscribe = useCallback(
    (ended: () => void) => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const look = () => {
        const left = since ? limit - elapsed(since) : 0;
        if (left === Infinity) return;
        if (left > 0) timer = setTimeout(look, Math.min(left, lookEvery));
        else ended();
      };
      look();
      return () => clearTimeout(timer);
    },
    [since, limit],
  );
  return useSyncExternalStore(subscribe, () => since !== undefined && elapsed(since) < limit);
}
