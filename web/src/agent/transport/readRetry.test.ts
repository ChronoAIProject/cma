import { afterEach, expect, it, vi } from 'vitest';
import { ApiError, retryAfterMilliseconds } from '@cma/client';
import { rateLimitDelay, readRetryDelay, retryUnavailable } from './readRetry';

afterEach(() => vi.restoreAllMocks());

it.each([429, 503])('honors the floor and limits retries on HTTP %i', async (status) => {
  vi.useFakeTimers();
  try {
    vi.spyOn(Math, 'random').mockReturnValue(0);
    const refusal = new ApiError(status, 'Unavailable', undefined, undefined, 4000);
    const read = vi.fn().mockRejectedValue(refusal);
    const result = retryUnavailable(new AbortController().signal, read).catch(
      (error: unknown) => error,
    );
    await vi.advanceTimersByTimeAsync(3999);
    expect(read.mock.calls).toEqual([[false]]);
    await vi.advanceTimersByTimeAsync(1);
    expect(read.mock.calls).toEqual([[false], [true]]);
    await vi.advanceTimersByTimeAsync(4000);
    expect(await result).toBe(refusal);
    expect(read.mock.calls).toEqual([[false], [true], [true]]);
  } finally {
    vi.useRealTimers();
  }
});

it('cancels a pending read retry with the opening signal', async () => {
  vi.useFakeTimers();
  try {
    const request = new AbortController();
    const read = vi.fn().mockRejectedValue(new ApiError(503, 'Unavailable'));
    const result = retryUnavailable(request.signal, read).catch((error: unknown) => error);
    await vi.advanceTimersByTimeAsync(0);
    request.abort();
    await vi.advanceTimersByTimeAsync(5000);
    expect(await result).toBe(request.signal.reason);
    expect(read).toHaveBeenCalledOnce();
  } finally {
    vi.useRealTimers();
  }
});
it.each([408, 429, 500, 502, 503, 504])('honors an explicit retry floor on %s', (status) => {
  vi.spyOn(Math, 'random').mockReturnValue(0);
  expect(rateLimitDelay(new ApiError(status, 'Retry later', undefined, undefined, 1000), 250)).toBe(
    1000,
  );
});

it.each([undefined, 0, -1, NaN, Infinity, 2_147_483_648])(
  'keeps the fallback for an absent or invalid server floor %s',
  (server) => {
    expect(
      rateLimitDelay(new ApiError(503, 'Unavailable', undefined, undefined, server), 375),
    ).toBe(375);
  },
);

it('backs off with positive jitter while never shortening server Retry-After', () => {
  vi.spyOn(Math, 'random').mockReturnValue(0.5);
  expect(readRetryDelay(new Error('offline'), 1)).toBe(1125);
  expect(readRetryDelay(new Error('offline'), 2)).toBe(2250);
  expect(readRetryDelay(new Error('offline'), 20)).toBe(30500);
  expect(readRetryDelay(new ApiError(429, 'Busy', undefined, undefined, 120_000), 1)).toBe(120500);
});
it.each(['15', new Date(Date.now() + 15_000).toUTCString()])(
  'preserves valid Retry-After %s',
  (header) => {
    const delay = retryAfterMilliseconds(
      new Response(null, { headers: { 'Retry-After': header } }),
    );
    expect(delay).toBeGreaterThan(13_000);
    expect(delay).toBeLessThanOrEqual(15_000);
  },
);
it.each(['', '-1', 'garbage', '999999999999999', new Date(0).toUTCString()])(
  'rejects unsafe Retry-After %s',
  (header) => {
    expect(
      retryAfterMilliseconds(new Response(null, { headers: { 'Retry-After': header } })),
    ).toBeUndefined();
  },
);

it('supplies one enforced retry schedule while preserving unrelated established cadence', async () => {
  vi.useFakeTimers();
  try {
    const { watchRecovery } = await import('../../data/readScheduler');
    const { createReadRuntime } = await import('../../data/readRuntime');
    const runtime = createReadRuntime();
    const { retrySchedule, rateLimitDelay } = await import('./readRetry');
    vi.spyOn(Math, 'random').mockReturnValue(0);
    const error = new ApiError(429, 'Busy', undefined, undefined, 12_000);
    expect(rateLimitDelay(error, 5000)).toBe(12_000);
    expect(rateLimitDelay(new ApiError(503, 'Offline'), 5000)).toBe(5000);
    const read = vi.fn(async () => retrySchedule(error, 1));
    const observer = watchRecovery(
      runtime,
      { identity: ['owner', 0, 'manager', 'agent', 'fixture', 'retry'] },
      read,
    );
    await vi.advanceTimersByTimeAsync(0);
    for (let i = 0; i < 11; i++) {
      observer.refresh('mutation');
      observer.refresh('event');
      await vi.advanceTimersByTimeAsync(1000);
    }
    expect(read).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1000);
    expect(read).toHaveBeenCalledTimes(2);
    observer.dispose();
    runtime.queryClient.clear();
  } finally {
    vi.useRealTimers();
  }
});
