import { focusManager, onlineManager } from '@tanstack/react-query';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createReadRuntime } from './readRuntime';
import { watchRecovery } from './readScheduler';

const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
beforeEach(() => {
  vi.useFakeTimers();
  focusManager.setFocused(true);
});
afterEach(() => {
  focusManager.setFocused(undefined);
  vi.useRealTimers();
});

it('preserves idle recovery across account invalidation and resubscription', async () => {
  const runtime = createReadRuntime();
  const options = {
    identity: ['owner', 1, 'responses', 'agent', 'fixture', 'queued-inputs'] as const,
    forgetOnDispose: false,
  };
  const read = vi.fn(async () => ({ cooldown: 2000 }));
  const first = watchRecovery(runtime, options, read);
  await tick();
  expect(read).toHaveBeenCalledOnce();

  focusManager.setFocused(false);
  await runtime.queryClient.invalidateQueries({ refetchType: 'none' });
  first.dispose();
  await tick(65_000);
  expect(read).toHaveBeenCalledOnce();
  focusManager.setFocused(true);
  const resumed = watchRecovery(runtime, options, read);
  await tick();
  expect(read).toHaveBeenCalledOnce();
  onlineManager.setOnline(false);
  onlineManager.setOnline(true);
  await tick();
  expect(read).toHaveBeenCalledOnce();
  resumed.refresh('mutation');
  await tick();
  expect(read).toHaveBeenCalledTimes(2);
  resumed.dispose();
  runtime.queryClient.clear();
});

it.each([299_999, 300_001])(
  'starts one fresh recovery after %i ms with a warm or evicted cache',
  async (gap) => {
    const runtime = createReadRuntime();
    const identity = ['owner', 1, 'responses', 'agent', 'fixture', 'queue'] as const;
    const read = vi.fn(async () => ({ cooldown: 2000 }));
    const first = watchRecovery(runtime, { identity, forgetOnDispose: false }, read);
    await tick();
    expect(read).toHaveBeenCalledOnce();
    focusManager.setFocused(false);
    first.dispose();
    await tick(gap);
    expect(runtime.queryClient.getQueryCache().getAll()).toHaveLength(gap < 300_000 ? 1 : 0);
    focusManager.setFocused(true);
    const resumed = watchRecovery(runtime, { identity, refetchOnMount: 'always' }, read);
    await tick();
    expect(read).toHaveBeenCalledTimes(2);
    await tick(60_000);
    expect(read).toHaveBeenCalledTimes(2);
    resumed.dispose();
    runtime.queryClient.clear();
  },
);
