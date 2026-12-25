import { ApiError } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import { retryUsageRead } from './retry';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('waits for the transient retry floor and returns an empty successful read', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const signal = new AbortController().signal;
  const load = vi
    .fn<(signal: AbortSignal) => Promise<string[]>>()
    .mockRejectedValueOnce(new ApiError(503, 'Try again', undefined, undefined, 2000))
    .mockResolvedValueOnce([]);
  const waiting = vi.fn();
  const result = retryUsageRead({}, signal, load, undefined, waiting);
  await vi.advanceTimersByTimeAsync(1999);
  expect(load).toHaveBeenCalledTimes(1);
  expect(waiting).toHaveBeenCalledWith(true);
  await vi.advanceTimersByTimeAsync(1);
  await expect(result).resolves.toEqual([]);
  expect(load).toHaveBeenCalledTimes(2);
  expect(waiting).toHaveBeenLastCalledWith(false);
});

it('surfaces permanent denial without retrying', async () => {
  const denied = new ApiError(403, 'Access denied');
  const load = vi.fn().mockRejectedValue(denied);
  await expect(retryUsageRead({}, new AbortController().signal, load)).rejects.toBe(denied);
  expect(load).toHaveBeenCalledOnce();
});

it('cancels a read before accepting a late transport response', async () => {
  const stop = new AbortController();
  let finish!: (value: string) => void;
  const load = vi.fn<(signal: AbortSignal) => Promise<string>>().mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const result = retryUsageRead({}, stop.signal, load);
  const rejection = expect(result).rejects.toMatchObject({ name: 'AbortError' });
  await vi.waitFor(() => expect(load).toHaveBeenCalledOnce());
  stop.abort();
  expect(load.mock.calls[0]?.[0].aborted).toBe(true);
  finish('late');
  await rejection;
  expect(load).toHaveBeenCalledOnce();
});

it.each([
  [1, undefined, 1000, 1100],
  [2, undefined, 2000, 2200],
  [5, undefined, 16_000, 17_600],
  [6, undefined, 30_000, 33_000],
  [2000, undefined, 30_000, 33_000],
  // A server delay outside a 429 is taken as it is. Only the local backoff is spread.
  [1, 20_000, 20_000, 20_000],
  [6, 20_000, 30_000, 33_000],
])(
  'plans usage failure %i with Retry-After %s between %i and %i ms ahead',
  async (failures, server, shortest, longest) => {
    vi.useFakeTimers();
    const random = vi.spyOn(Math, 'random');
    const failure = new ApiError(503, 'Try again', undefined, undefined, server);
    for (const [sample, wait] of [
      [0, shortest],
      [1, longest],
    ] as const) {
      random.mockReturnValue(sample);
      const state = { failures: failures - 1, retryAt: 0 };
      await expect(
        retryUsageRead(
          {},
          new AbortController().signal,
          () => Promise.reject(failure),
          state,
          undefined,
          0,
        ),
      ).rejects.toBe(failure);
      expect(state).toEqual({ failures, retryAt: Date.now() + wait });
    }
  },
);
