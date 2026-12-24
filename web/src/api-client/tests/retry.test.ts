import { afterEach, expect, it, vi } from 'vitest';
import { ApiError, retryDelay, serverDelay, waitForDelay, waitUntil } from '../index.js';

const read = (error: unknown, failures: number, base?: number) =>
  retryDelay(error, failures, 'read', base);
const refusal = (status: number, retryAfterMs?: number) =>
  new ApiError(status, 'Synthetic refusal', undefined, undefined, retryAfterMs);

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

// Without jitter, with half of it, and with all of it.
it.each([
  [1, undefined, [1000, 1125, 1250]],
  [2, undefined, [2000, 2250, 2500]],
  [3, undefined, [4000, 4500, 5000]],
  [4, undefined, [8000, 8500, 9000]],
  [5, undefined, [16_000, 16_500, 17_000]],
  [6, undefined, [30_000, 30_500, 31_000]],
  [20, undefined, [30_000, 30_500, 31_000]],
  [0, undefined, [1000, 1125, 1250]],
  [1, 250, [250, 282, 313]],
  [2, 2000, [4000, 4500, 5000]],
  [20, 250, [8000, 8500, 9000]],
  [2, 5000, [10_000, 10_500, 11_000]],
  [20, 0, [0, 0, 0]],
])('backs off an ordinary read after %i failures from a base of %s', (failures, base, waits) => {
  const random = vi.spyOn(Math, 'random');
  for (const [index, wait] of waits.entries()) {
    random.mockReturnValue(index / 2);
    expect(read(new Error('offline'), failures, base)).toBe(wait);
  }
});

it.each([
  [500, 1, [1000, 1125, 1250]],
  [3000, 1, [3000, 3375, 3750]],
  [3000, 4, [8000, 8500, 9000]],
  [120_000, 1, [120_000, 120_500, 121_000]],
  [2_147_483_647, 1, [2_147_483_647, 2_147_483_647, 2_147_483_647]],
])('never retries a read before a server delay of %i ms', (server, failures, waits) => {
  const random = vi.spyOn(Math, 'random');
  for (const [index, wait] of waits.entries()) {
    random.mockReturnValue(index / 2);
    expect(read(refusal(503, server), failures)).toBe(wait);
  }
});

it.each([
  ['account', 1, undefined, 3000],
  ['account', 2, undefined, 6000],
  ['account', 3, undefined, 12_000],
  ['account', 4, undefined, 24_000],
  ['account', 5, undefined, 30_000],
  ['account', 50, undefined, 30_000],
  ['account', 1, 90_000, 90_000],
  ['connect', 1, undefined, 2000],
  ['connect', 2, undefined, 4000],
  ['connect', 3, undefined, 8000],
  ['connect', 4, undefined, 15_000],
  ['connect', 10_000, undefined, 15_000],
  ['connect', 4, 10_000, 15_000],
] as const)(
  'spaces %s failure %i with Retry-After %s without jitter',
  (policy, failures, server, wait) => {
    vi.spyOn(Math, 'random').mockReturnValue(1);
    expect(retryDelay(refusal(503, server), failures, policy)).toBe(wait);
  },
);

it.each([
  [503, 1, undefined, 1000, 1100],
  [503, 5, undefined, 16_000, 17_600],
  [503, 6, undefined, 30_000, 33_000],
  [503, 1, 20_000, 20_000, 20_000],
  [429, 1, undefined, 60_000, 66_000],
  [429, 6, undefined, 60_000, 66_000],
  [429, 1, 500, 1000, 1100],
  [429, 1, 30_000, 30_000, 33_000],
])(
  'spaces usage HTTP %i, failure %i with Retry-After %s',
  (status, failures, server, shortest, longest) => {
    const random = vi.spyOn(Math, 'random').mockReturnValue(0);
    expect(retryDelay(refusal(status, server), failures, 'usage')).toBe(shortest);
    random.mockReturnValue(1);
    expect(retryDelay(refusal(status, server), failures, 'usage')).toBe(longest);
  },
);

it.each([undefined, NaN, Infinity, -1, 0, 0.5, 2_147_483_648])(
  'ignores a server delay of %s',
  (delay) => {
    expect(serverDelay(refusal(503, delay))).toBeUndefined();
  },
);

it('reads a server delay only from a service refusal', () => {
  expect(serverDelay(refusal(503, 2_147_483_647))).toBe(2_147_483_647);
  expect(serverDelay({ status: 503, retryAfterMs: 1000 })).toBeUndefined();
  expect(serverDelay(undefined)).toBeUndefined();
});

it('waits until a deadline', async () => {
  vi.useFakeTimers();
  const settled = vi.fn();
  void waitUntil(Date.now() + 1000, new AbortController().signal).then(settled);
  await vi.advanceTimersByTimeAsync(999);
  expect(settled).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(settled).toHaveBeenCalledOnce();
});

it('stops waiting with the reason of its signal and leaves no timer', async () => {
  vi.useFakeTimers();
  const stop = new AbortController();
  const waiting = expect(waitForDelay(1000, stop.signal)).rejects.toBe('left the page');
  stop.abort('left the page');
  await waiting;
  await expect(waitForDelay(1000, stop.signal)).rejects.toBe('left the page');
  expect(vi.getTimerCount()).toBe(0);
});
