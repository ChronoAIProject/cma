import { afterEach, expect, it, vi } from 'vitest';
import { ApiError } from '../index.js';
import { readRetryDelay } from '../../agent/transport/readRetry';

const read = readRetryDelay;
const refusal = (status: number, retryAfterMs?: number) =>
  new ApiError(status, 'Synthetic refusal', undefined, undefined, retryAfterMs);

afterEach(() => vi.restoreAllMocks());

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
