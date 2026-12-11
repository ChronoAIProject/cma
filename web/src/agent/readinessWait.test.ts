import { afterEach, expect, it, vi } from 'vitest';
import { ReadinessWake, readinessDelay } from './readinessWait';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('backs off with bounded jitter and never waits more than 5.5 seconds', () => {
  vi.spyOn(Math, 'random').mockReturnValue(0);
  expect([0, 1, 2, 3, 50].map((n) => readinessDelay(n))).toEqual([900, 1800, 3600, 4500, 4500]);
  vi.mocked(Math.random).mockReturnValue(1);
  expect(readinessDelay(50)).toBe(5500);
});

it('forwards hints only to current subscribers', () => {
  const wake = new ReadinessWake();
  const listener = vi.fn();
  const unsubscribe = wake.subscribe(listener);
  wake.hint();
  expect(listener).toHaveBeenCalledOnce();
  unsubscribe();
  wake.hint();
  expect(listener).toHaveBeenCalledOnce();
});
