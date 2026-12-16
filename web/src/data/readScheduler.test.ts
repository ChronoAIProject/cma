import { renderHook } from '@testing-library/react';
import { focusManager } from '@tanstack/react-query';
import { ApiError } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createReadRuntime, registerReadAuthority } from './readRuntime';
import {
  readOnce,
  useScheduledRead,
  watchRecovery,
  watchRead,
  type ReadDescriptor,
  type ReadResult,
} from './readScheduler';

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

it.each(['before', 'during', 'after'] as const)(
  'shares a lifecycle cadence read with focus %s it in an available tab',
  async (when) => {
    const runtime = createReadRuntime();
    let complete!: (result: ReadResult<string>) => void;
    const read = vi
      .fn<ReadDescriptor<string>['read']>()
      .mockResolvedValueOnce({ value: 'initial' })
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            complete = resolve;
          }),
      )
      .mockResolvedValue({ value: 'updated' });
    const observer = watchRead(
      runtime,
      {
        ...descriptor(read),
        resourceClass: 'lifecycle',
        activity: 'idle',
        pendingActivity: () => undefined,
      },
      vi.fn(),
    );
    try {
      await tick(59_999);
      if (when === 'before') window.dispatchEvent(new Event('focus'));
      await tick(1);
      expect(read).toHaveBeenCalledTimes(2);
      if (when === 'during') window.dispatchEvent(new Event('focus'));
      await tick(100);
      expect(read.mock.calls[1]![0].aborted).toBe(false);
      complete({ value: 'updated' });
      await tick();
      if (when === 'after') window.dispatchEvent(new Event('focus'));
      await tick(100);
      expect(read).toHaveBeenCalledTimes(2);
    } finally {
      observer.dispose();
      runtime.queryClient.clear();
    }
  },
);

it('renews a cancelled cadence read when a hidden tab returns', async () => {
  const runtime = createReadRuntime();
  const read = vi
    .fn<ReadDescriptor<string>['read']>()
    .mockResolvedValueOnce({ value: 'initial' })
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockResolvedValue({ value: 'updated' });
  const observer = watchRead(
    runtime,
    {
      ...descriptor(read),
      resourceClass: 'lifecycle',
      activity: 'idle',
      pendingActivity: () => undefined,
    },
    vi.fn(),
  );
  try {
    await tick(60_000);
    expect(read).toHaveBeenCalledTimes(2);
    focusManager.setFocused(false);
    expect(read.mock.calls[1]![0].aborted).toBe(true);
    await tick(1_000);
    expect(read).toHaveBeenCalledTimes(2);
    focusManager.setFocused(true);
    await tick();
    expect(read).toHaveBeenCalledTimes(3);
    expect(observer.getSnapshot()).toMatchObject({ kind: 'ready', result: { value: 'updated' } });
  } finally {
    observer.dispose();
    runtime.queryClient.clear();
  }
});

it('rechecks a refused parent only on an admitted explicit retry', async () => {
  const runtime = createReadRuntime();
  const refusal = new ApiError(403, 'Denied', undefined, undefined, 5000);
  const read = vi
    .fn<ReadDescriptor<string>['read']>()
    .mockRejectedValueOnce(refusal)
    .mockResolvedValue({ value: 'verified' });
  const parent = descriptor(read);
  const child = watchRead(
    runtime,
    {
      ...parent,
      identity: ['owner', 1, 'manager', 'workspace', 'fixture', 'hierarchy'],
      read: (signal, _publish, _previous, refusal) => readOnce(runtime, parent, signal, !!refusal),
    },
    vi.fn(),
  );
  await tick();
  expect(child.getSnapshot()).toMatchObject({ kind: 'error', httpStatus: 403 });
  await expect(readOnce(runtime, parent)).rejects.toBe(refusal);
  await expect(readOnce(runtime, parent, undefined, true)).rejects.toMatchObject({
    name: 'AbortError',
  });
  focusManager.setFocused(false);
  child.refresh('user');
  await tick(5000);
  expect(read).toHaveBeenCalledOnce();
  focusManager.setFocused(true);
  await tick();
  expect(read).toHaveBeenCalledTimes(2);
  expect(child.getSnapshot()).toMatchObject({ kind: 'ready', result: { value: 'verified' } });
  child.dispose();
  runtime.queryClient.clear();
});

it('does not let a disabled hook retain an enabled peer’s request', async () => {
  const runtime = createReadRuntime();
  let incoming!: AbortSignal;
  const read = vi.fn((signal: AbortSignal) => {
    incoming = signal;
    return new Promise<ReadResult<string>>(() => {});
  });
  const disabled = renderHook(() =>
    useScheduledRead({ ...descriptor(read), enabled: false }, runtime),
  );
  const active = watchRead(runtime, descriptor(read), vi.fn());
  await tick();
  expect(read).toHaveBeenCalledOnce();
  expect(incoming.aborted).toBe(false);
  active.dispose();
  expect(incoming.aborted).toBe(true);
  expect(disabled.result.current.observation).toEqual({ kind: 'pending' });
  disabled.unmount();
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

it.each([
  [503, undefined, 30_000],
  [429, 1000, 30_000],
  [503, 1000, 30_000],
  [503, 90_000, 90_000],
])(
  'schedules an automatic hierarchy retry after HTTP %i with floor %s',
  async (status, retryAfter, cadence) => {
    const runtime = createReadRuntime();
    const read = vi
      .fn<ReadDescriptor<string>['read']>()
      .mockRejectedValueOnce(new ApiError(status, 'Unavailable', undefined, undefined, retryAfter))
      .mockResolvedValue({ value: 'recovered' });
    const hierarchy = {
      ...descriptor(read),
      resourceClass: 'hierarchy',
      activity: 'idle',
    } as const;
    const first = watchRead(runtime, hierarchy, vi.fn());
    const second = watchRead(runtime, hierarchy, vi.fn());
    try {
      await tick();
      expect(read).toHaveBeenCalledOnce();
      await tick(cadence - 1);
      expect(read).toHaveBeenCalledOnce();
      await tick(1);
      expect(read).toHaveBeenCalledTimes(2);
      expect(first.getSnapshot()).toMatchObject({ kind: 'ready', result: { value: 'recovered' } });
      expect(second.getSnapshot()).toMatchObject({ kind: 'ready', result: { value: 'recovered' } });
    } finally {
      second.dispose();
      first.dispose();
      runtime.queryClient.clear();
    }
  },
);

it('lets an explicit hierarchy retry use the server floor', async () => {
  const runtime = createReadRuntime();
  const read = vi
    .fn<ReadDescriptor<string>['read']>()
    .mockRejectedValueOnce(new ApiError(429, 'Wait', undefined, undefined, 1000))
    .mockResolvedValue({ value: 'recovered' });
  const active = watchRead(
    runtime,
    { ...descriptor(read), resourceClass: 'hierarchy', activity: 'idle' },
    vi.fn(),
  );
  try {
    await tick();
    active.refresh('user');
    await tick(999);
    expect(read).toHaveBeenCalledOnce();
    await tick(1);
    expect(read).toHaveBeenCalledTimes(2);
  } finally {
    active.dispose();
    runtime.queryClient.clear();
  }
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
  expect(active.getSnapshot()).toEqual({ kind: 'pending' });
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

it.each([undefined, 'event', 'mutation'] as const)(
  'consumes only the event covered by a successful read, with later hint %s',
  async (laterHint) => {
    const runtime = createReadRuntime();
    let finish!: (sample: ReadResult<string>) => void;
    const read = vi
      .fn<ReadDescriptor<string>['read']>()
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finish = resolve;
          }),
      )
      .mockResolvedValue({ value: 'updated', recovery: { kind: 'settled' } });
    const watcher = watchRead(
      runtime,
      { ...descriptor(read), resourceClass: 'conversation' },
      vi.fn(),
    );
    await tick();
    watcher.refresh('event');
    const acknowledge = watcher.captureEvent();
    if (laterHint) watcher.refresh(laterHint);
    acknowledge();
    finish({ value: 'initial', recovery: { kind: 'pending' } });
    await tick(1);
    expect(read).toHaveBeenCalledTimes(laterHint ? 2 : 1);
    watcher.dispose();
    runtime.queryClient.clear();
  },
);

it('delivers a reentrant visibility notification to the current hook and releases it on unmount', () => {
  const read = vi.fn(async () => ({ value: 'ready' }));
  const previous = vi.fn();
  const current = vi.fn();
  const hook = renderHook(({ onHidden }) => useScheduledRead({ ...descriptor(read), onHidden }), {
    initialProps: { onHidden: previous },
  });
  hook.rerender({ onHidden: current });
  // A browser visibility notification can reenter the scheduler during React work.
  const onRecoverableError = vi.fn();
  const notification = renderHook(() => focusManager.setFocused(false), { onRecoverableError });
  notification.unmount();
  expect(onRecoverableError).not.toHaveBeenCalled();
  expect(previous).not.toHaveBeenCalled();
  expect(current).toHaveBeenCalledOnce();
  hook.unmount();
  focusManager.setFocused(true);
  focusManager.setFocused(false);
  expect(current).toHaveBeenCalledOnce();
});

it('keeps recovery progressing during an event storm and stops after settlement', async () => {
  const runtime = createReadRuntime();
  const read = vi.fn(async () => ({ next: 2000, cooldown: 2000 }));
  const watcher = watchRecovery(
    runtime,
    { identity: descriptor(async () => ({ value: 'fixture' })).identity },
    read,
  );
  await tick();
  for (let n = 0; n < 300; n++) {
    watcher.refresh('event');
    await tick(200);
  }
  expect(read).toHaveBeenCalledTimes(31);
  watcher.dispose();
  runtime.queryClient.clear();
});

it('cancels hidden recovery and restarts once on foreground, ignoring the late request', async () => {
  const runtime = createReadRuntime();
  const identity = descriptor(async () => ({ value: 'fixture' })).identity;
  let finish!: () => void;
  let firstSignal!: AbortSignal;
  const read = vi
    .fn()
    .mockImplementationOnce((signal: AbortSignal) => {
      firstSignal = signal;
      return new Promise((resolve) => {
        finish = () => resolve({ next: 100, cooldown: 100 });
      });
    })
    .mockResolvedValue(undefined);
  const watcher = watchRecovery(runtime, { identity }, read);
  await tick();
  expect(read).toHaveBeenCalledOnce();
  focusManager.setFocused(false);
  expect(firstSignal.aborted).toBe(true);
  finish();
  await tick(60000);
  expect(read).toHaveBeenCalledOnce();
  focusManager.setFocused(true);
  await tick();
  expect(read).toHaveBeenCalledTimes(2);
  watcher.refresh('event');
  await tick(60000);
  expect(read).toHaveBeenCalledTimes(2);
  watcher.dispose();
  runtime.queryClient.clear();
});

it('keeps event-driven recovery parked on foreground return until a real hint arrives', async () => {
  const runtime = createReadRuntime();
  const identity = descriptor(async () => ({ value: 'fixture' })).identity;
  const read = vi.fn(async () => ({ cooldown: 2000 }));
  const watcher = watchRecovery(runtime, { identity }, read);
  await tick();
  expect(read).toHaveBeenCalledOnce();
  focusManager.setFocused(false);
  await tick(65_000);
  focusManager.setFocused(true);
  await tick(1000);
  expect(read).toHaveBeenCalledOnce();
  watcher.refresh('event');
  await tick();
  expect(read).toHaveBeenCalledTimes(2);
  watcher.dispose();
  runtime.queryClient.clear();
});

it('serves deferred hints for the same identity with one foreground read', async () => {
  const runtime = createReadRuntime();
  const identity = descriptor(async () => ({ value: 'fixture' })).identity;
  const read = vi.fn(async () => ({ cooldown: 2000 }));
  const first = watchRecovery(runtime, { identity }, read);
  const second = watchRecovery(runtime, { identity }, read);
  await tick();
  expect(read).toHaveBeenCalledOnce();
  focusManager.setFocused(false);
  first.refresh('event');
  second.refresh('event');
  await tick(500);
  focusManager.setFocused(true);
  await tick(1499);
  expect(read).toHaveBeenCalledOnce();
  await tick(1);
  expect(read).toHaveBeenCalledTimes(2);
  await tick(30_000);
  expect(read).toHaveBeenCalledTimes(2);
  first.dispose();
  second.dispose();
  runtime.queryClient.clear();
});

it('publishes a settled semantic result to a later subscriber', async () => {
  const runtime = createReadRuntime();
  const read = vi.fn(async () => ({ value: 'shared', recovery: { kind: 'settled' as const } }));
  const firstListener = vi.fn();
  const first = watchRead(runtime, descriptor(read), firstListener);
  await tick();
  expect(firstListener.mock.calls.some(([value]) => value.kind === 'ready')).toBe(true);
  first.dispose();

  const secondListener = vi.fn();
  const second = watchRead(runtime, descriptor(read), secondListener);
  await tick();
  expect(secondListener).toHaveBeenCalledWith({
    kind: 'ready',
    result: { value: 'shared', recovery: { kind: 'settled' } },
    refreshing: false,
  });
  expect(read).toHaveBeenCalledOnce();
  second.dispose();
  runtime.queryClient.clear();
});
