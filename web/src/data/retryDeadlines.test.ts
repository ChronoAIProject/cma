import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createRetryDeadlines } from './retryDeadlines';

interface Refusal {
  readonly retryAt: number;
  readonly failures?: number;
  readonly status?: number;
}

let start = 0;
beforeEach(() => {
  vi.useFakeTimers();
  start = Date.now();
});
afterEach(() => vi.useRealTimers());

it('only moves a deadline later and keeps the details of the refusal that set it', () => {
  const deadlines = createRetryDeadlines<Refusal>();
  const owner = {};
  deadlines.extend(owner, 'a', { retryAt: start + 5000, status: 503 });
  expect(deadlines.extend(owner, 'a', { retryAt: start + 1000, status: 429 })).toMatchObject({
    retryAt: start + 5000,
    status: 503,
  });
  deadlines.extend(owner, 'a', { retryAt: start + 5000, status: 429 });
  expect(deadlines.get(owner, 'a')).toMatchObject({ retryAt: start + 5000, status: 503 });
  deadlines.extend(owner, 'a', { retryAt: start + 9000, status: 429 });
  expect(deadlines.get(owner, 'a')).toMatchObject({ retryAt: start + 9000, status: 429 });
});

it('keeps the highest failure count until a deadline passes', () => {
  const deadlines = createRetryDeadlines<Refusal>();
  const owner = {};
  deadlines.extend(owner, 'a', { retryAt: start + 5000, failures: 1 });
  deadlines.extend(owner, 'a', { retryAt: start + 1000, failures: 4 });
  deadlines.extend(owner, 'a', { retryAt: start + 6000, failures: 2 });
  expect(deadlines.get(owner, 'a')).toEqual({ retryAt: start + 6000, failures: 4 });
  vi.advanceTimersByTime(6000);
  expect(deadlines.get(owner, 'a')?.failures).toBe(4);
  deadlines.extend(owner, 'a', { retryAt: start + 7000, failures: 1 });
  expect(deadlines.get(owner, 'a')).toEqual({ retryAt: start + 7000, failures: 1 });
});

it('separates owners, keys and stores', () => {
  const deadlines = createRetryDeadlines();
  const owner = {};
  deadlines.extend(owner, 'a', { retryAt: start + 1000 });
  expect(deadlines.get(owner, 'b')).toBeUndefined();
  expect(deadlines.get({}, 'a')).toBeUndefined();
  expect(createRetryDeadlines().get(owner, 'a')).toBeUndefined();
  deadlines.reset(owner);
  expect(deadlines.get(owner, 'a')).toBeUndefined();
});

it('never clears a deadline newer than the one that was observed', () => {
  const deadlines = createRetryDeadlines();
  const owner = {};
  const observed = deadlines.extend(owner, 'a', { retryAt: start + 1000 });
  const newer = deadlines.extend(owner, 'a', { retryAt: start + 2000 });
  deadlines.clear(owner, 'a', observed);
  deadlines.clear(owner, 'a', undefined);
  expect(deadlines.get(owner, 'a')).toBe(newer);
  deadlines.clear(owner, 'a', newer);
  expect(deadlines.get(owner, 'a')).toBeUndefined();
});

it('shares one overflow deadline once full, and makes room as deadlines pass', () => {
  const deadlines = createRetryDeadlines({ limit: 2 });
  const owner = {};
  deadlines.extend(owner, 'a', { retryAt: start + 1000 });
  deadlines.extend(owner, 'b', { retryAt: start + 9000 });
  expect(deadlines.overflow(owner)).toBeUndefined();
  deadlines.extend(owner, 'c', { retryAt: start + 5000 });
  deadlines.extend(owner, 'd', { retryAt: start + 3000 });
  expect(deadlines.overflow(owner)?.retryAt).toBe(start + 5000);
  expect(deadlines.get(owner, 'c')).toBeUndefined();
  expect(deadlines.get(owner, 'a')?.retryAt).toBe(start + 1000);

  // A key that already has an entry keeps extending it in a full store.
  deadlines.extend(owner, 'b', { retryAt: start + 10_000 });
  expect(deadlines.get(owner, 'b')?.retryAt).toBe(start + 10_000);

  vi.advanceTimersByTime(1000);
  deadlines.extend(owner, 'c', { retryAt: start + 6000 });
  expect(deadlines.get(owner, 'c')?.retryAt).toBe(start + 6000);
  expect(deadlines.get(owner, 'a')).toBeUndefined();
});

it('forgets passed deadlines on its own clock', () => {
  let monotonic = 0;
  const deadlines = createRetryDeadlines({ now: () => monotonic });
  const owner = {};
  deadlines.extend(owner, 'a', { retryAt: 1000 });
  vi.setSystemTime(start + 60_000);
  deadlines.extend(owner, 'b', { retryAt: 2000 });
  expect(deadlines.get(owner, 'a')?.retryAt).toBe(1000);
  monotonic = 1000;
  deadlines.extend(owner, 'b', { retryAt: 3000 });
  expect(deadlines.get(owner, 'a')).toBeUndefined();
});
