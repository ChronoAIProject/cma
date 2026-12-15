import { focusManager } from '@tanstack/react-query';
import { ApiError } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createReadRuntime } from './readRuntime';
import { watchRead, type PendingReadActivity, type ReadResult } from './readScheduler';

beforeEach(() => {
  vi.useFakeTimers();
  focusManager.setFocused(true);
});

afterEach(() => {
  focusManager.setFocused(undefined);
  vi.useRealTimers();
});

function fixture() {
  const runtime = createReadRuntime();
  const read = vi.fn(async (): Promise<ReadResult<string>> => ({ value: 'idle' }));
  let activity: PendingReadActivity | undefined;
  const subscription = watchRead(
    runtime,
    {
      identity: ['owner', 1, 'manager', 'sandbox', 'fixture', 'lifecycle'],
      resourceClass: 'lifecycle',
      activity: 'idle',
      pendingActivity: () => activity,
      enabled: true,
      read,
    },
    vi.fn(),
  );
  return {
    read,
    subscription,
    setActivity(value: PendingReadActivity | undefined) {
      activity = value;
      subscription.resume();
    },
    dispose() {
      subscription.dispose();
      runtime.queryClient.clear();
    },
  };
}

it('uses the 2/5/15 second cadence for unchanged data within the absolute window', async () => {
  const current = fixture();
  try {
    await vi.advanceTimersByTimeAsync(0);
    current.setActivity({ expiresAt: performance.now() + 30_000 });
    let reads = 1;
    for (const interval of [2000, 5000, 15_000]) {
      await vi.advanceTimersByTimeAsync(interval - 1);
      expect(current.read).toHaveBeenCalledTimes(reads);
      await vi.advanceTimersByTimeAsync(1);
      reads += 1;
      expect(current.read).toHaveBeenCalledTimes(reads);
    }
    await vi.advanceTimersByTimeAsync(15_000);
    expect(current.read).toHaveBeenCalledTimes(4);
    await vi.advanceTimersByTimeAsync(45_000);
    expect(current.read).toHaveBeenCalledTimes(5);
  } finally {
    current.dispose();
  }
});

it('preserves a retry floor longer than the attempt, including through visibility changes', async () => {
  const current = fixture();
  try {
    await vi.advanceTimersByTimeAsync(0);
    current.read.mockRejectedValueOnce(new ApiError(503, 'fixture', undefined, undefined, 90_000));
    current.setActivity({ expiresAt: performance.now() + 30_000 });
    await vi.advanceTimersByTimeAsync(2000);
    expect(current.read).toHaveBeenCalledTimes(2);
    focusManager.setFocused(false);
    await vi.advanceTimersByTimeAsync(30_000);
    focusManager.setFocused(true);
    await vi.advanceTimersByTimeAsync(59_999);
    expect(current.read).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(current.read).toHaveBeenCalledTimes(3);
  } finally {
    current.dispose();
  }
});

it('does not erase a server pending observation or permit a refused recheck', async () => {
  const current = fixture();
  try {
    await vi.advanceTimersByTimeAsync(0);
    current.read.mockResolvedValueOnce({ value: 'changing', activity: 'pending' });
    const activity = { expiresAt: performance.now() + 30_000 };
    current.setActivity(activity);
    await vi.advanceTimersByTimeAsync(2000);
    current.setActivity(undefined);
    current.read.mockRejectedValueOnce(new ApiError(403, 'fixture'));
    await vi.advanceTimersByTimeAsync(2000);
    expect(current.read).toHaveBeenCalledTimes(3);
    current.setActivity(activity);
    current.subscription.refresh('event');
    await vi.advanceTimersByTimeAsync(90_000);
    expect(current.read).toHaveBeenCalledTimes(3);
  } finally {
    current.dispose();
  }
});
