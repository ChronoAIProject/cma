import { ApiError, TransportError } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { createQueryClient } from './queryClient';

it.each([
  [new TransportError('network unavailable'), 4],
  [new ApiError(503, 'service unavailable'), 4],
  [new ApiError(403, 'access denied'), 1],
  [new Error('unexpected failure'), 1],
])('bounds retries for %s to %i attempts', async (failure, attempts) => {
  const client = createQueryClient();
  const queryFn = vi.fn().mockRejectedValue(failure);
  try {
    await expect(
      client.fetchQuery({ queryKey: ['owner', 'retry'], queryFn, retryDelay: 0 }),
    ).rejects.toBe(failure);
    expect(queryFn).toHaveBeenCalledTimes(attempts);
  } finally {
    client.clear();
  }
});

it('honors Retry-After when delaying the first retry', () => {
  const delay = createQueryClient().getDefaultOptions().queries?.retryDelay;
  expect(typeof delay).toBe('function');
  if (typeof delay === 'function') {
    expect(
      delay(0, new ApiError(429, 'try later', undefined, undefined, 9_000)),
    ).toBeGreaterThanOrEqual(9_000);
  }
});
