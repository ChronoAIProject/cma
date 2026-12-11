import { focusManager } from '@tanstack/react-query';
import { ApiError } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createReadRuntime, registerReadAuthority } from './readRuntime';
import { readOnce, watchRead, type ReadDescriptor, type ReadResult } from './readScheduler';

const descriptor = (read: ReadDescriptor<string>['read']): ReadDescriptor<string> => ({
  identity: ['owner', 1, 'manager', 'sandbox', 'fixture', 'detail'],
  resourceClass: 'operation',
  activity: 'pending',
  enabled: true,
  read,
});
const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
beforeEach(() => {
  vi.useFakeTimers();
  focusManager.setFocused(true);
});
afterEach(() => {
  focusManager.setFocused(undefined);
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it('deduplicates independent watchers and aborts transport only after the last one leaves', async () => {
  const runtime = createReadRuntime();
  let signal!: AbortSignal;
  const read = vi.fn((incoming: AbortSignal) => {
    signal = incoming;
    return new Promise<ReadResult<string>>(() => {});
  });
  const firstListener = vi.fn();
  const secondListener = vi.fn();
  const first = watchRead(runtime, descriptor(read), firstListener);
  const second = watchRead(runtime, descriptor(read), secondListener);
  await tick();
  expect(read).toHaveBeenCalledTimes(1);
  expect(firstListener).toHaveBeenCalledWith({ kind: 'pending' });
  expect(secondListener).toHaveBeenCalledWith({ kind: 'pending' });
  first.dispose();
  expect(signal.aborted).toBe(false);
  second.dispose();
  expect(signal.aborted).toBe(true);
  runtime.queryClient.clear();
});

it('aborts an imperative caller without aborting an identical outstanding subscriber', async () => {
  const runtime = createReadRuntime();
  let resolve!: (value: ReadResult<string>) => void;
  let incoming!: AbortSignal;
  const read = vi.fn((signal: AbortSignal) => {
    incoming = signal;
    return new Promise<ReadResult<string>>((done) => {
      resolve = done;
    });
  });
  const controller = new AbortController();
  const first = readOnce(runtime, descriptor(read), controller.signal);
  const second = readOnce(runtime, descriptor(read));
  const aborted = expect(first).rejects.toMatchObject({ name: 'AbortError' });
  controller.abort();
  await aborted;
  expect(incoming.aborted).toBe(false);
  resolve({ value: 'ready' });
  await expect(second).resolves.toEqual({ value: 'ready' });
  expect(read).toHaveBeenCalledTimes(1);
  runtime.queryClient.clear();
});

it('blocks disabled or stale authority at dispatch and ignores a late old-scope reply', async () => {
  const runtime = createReadRuntime();
  const grant = new AbortController();
  const release = registerReadAuthority(runtime, {
    viewer: 'owner',
    epoch: 1,
    signal: grant.signal,
    canRead: () => true,
  });
  let resolve!: (value: ReadResult<string>) => void;
  const read = vi.fn(
    () =>
      new Promise<ReadResult<string>>((done) => {
        resolve = done;
      }),
  );
  const listener = vi.fn();
  const disabled = watchRead(runtime, { ...descriptor(read), enabled: false }, listener);
  await tick(30000);
  expect(read).not.toHaveBeenCalled();
  disabled.dispose();
  const active = watchRead(runtime, descriptor(read), listener);
  await tick();
  expect(read).toHaveBeenCalledOnce();
  grant.abort();
  release();
  resolve({ value: 'old' });
  await tick();
  expect(active.getSnapshot()).toEqual({ kind: 'pending' });
  active.refresh('user');
  await tick(30000);
  expect(read).toHaveBeenCalledOnce();
  expect(listener.mock.calls.some(([observation]) => observation.kind === 'ready')).toBe(false);
  active.dispose();
  runtime.queryClient.clear();
});

it('pauses in hidden tabs, respects Retry-After and stops after refusal', async () => {
  const runtime = createReadRuntime();
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  focusManager.setFocused(false);
  const read = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(429, 'Wait', undefined, undefined, 12000))
    .mockRejectedValueOnce(new ApiError(403, 'Denied'))
    .mockResolvedValue({ value: 'verified', recovery: { kind: 'settled' } });
  const active = watchRead(runtime, descriptor(read), vi.fn());
  await tick(30000);
  expect(read).not.toHaveBeenCalled();
  hidden.mockReturnValue(false);
  focusManager.setFocused(true);
  await tick();
  expect(read).toHaveBeenCalledOnce();
  active.refresh('user');
  await tick(11999);
  expect(read).toHaveBeenCalledOnce();
  await tick(1);
  expect(read).toHaveBeenCalledTimes(2);
  expect(active.getSnapshot()).toMatchObject({ kind: 'error', httpStatus: 403 });
  active.refresh('event');
  await tick(60000);
  expect(read).toHaveBeenCalledTimes(2);
  active.refresh('user');
  await tick();
  expect(read).toHaveBeenCalledTimes(3);
  expect(active.getSnapshot()).toMatchObject({ kind: 'ready', result: { value: 'verified' } });
  await tick(60000);
  expect(read).toHaveBeenCalledTimes(3);
  active.dispose();
  runtime.queryClient.clear();
});

it('holds the first recovery deadline across hints and coalesces an in-flight mutation', async () => {
  const runtime = createReadRuntime();
  let finish!: (result: ReadResult<string>) => void;
  const read = vi
    .fn<ReadDescriptor<string>['read']>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValue({ value: 'complete', recovery: { kind: 'settled' } });
  const active = watchRead(
    runtime,
    { ...descriptor(read), notBefore: Date.now() + 20_000 },
    vi.fn(),
  );
  active.refresh('user');
  focusManager.setFocused(false);
  focusManager.setFocused(true);
  await tick(19_999);
  expect(read).not.toHaveBeenCalled();
  await tick(1);
  expect(read).toHaveBeenCalledOnce();
  for (let index = 0; index < 20; index++) {
    active.refresh('event');
    active.refresh('mutation');
  }
  expect(read).toHaveBeenCalledOnce();
  finish({ value: 'waiting', recovery: { kind: 'pending', hintAt: Date.now() + 2000 } });
  await tick(100);
  expect(read).toHaveBeenCalledTimes(2);
  await tick(60_000);
  expect(read).toHaveBeenCalledTimes(2);
  active.dispose();
  runtime.queryClient.clear();
});
