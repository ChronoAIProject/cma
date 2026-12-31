import { focusManager, QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import {
  clearAuthorizedRetries,
  clearObservedRetryFloor,
  rememberRetryFloor,
  retryFloor,
  waitForRetryFloor,
} from './authorizedRetry';
import { useAuthorizedQuery } from './useAuthorizedQuery';

afterEach(() => {
  focusManager.setFocused(undefined);
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each([false, true])(
  'waits for the latest floor after a wake (backgrounded: %s)',
  async (hidden) => {
    vi.useFakeTimers();
    focusManager.setFocused(true);
    const client = new QueryClient();
    const scope = 'quota';
    const start = Date.now();
    const throttle = (retryAt: number) =>
      rememberRetryFloor(client, scope, { retryAt, failures: 1, httpStatus: 429 });
    throttle(start + 1000);
    const settled = vi.fn();
    const waiter = waitForRetryFloor(client, scope, new AbortController().signal).then(settled);
    if (hidden) focusManager.setFocused(false);
    else throttle(start + 3000);
    await vi.advanceTimersByTimeAsync(1000);
    expect(settled).not.toHaveBeenCalled();
    if (hidden) {
      throttle(start + 3000);
      focusManager.setFocused(true);
    }
    const extended = retryFloor(client, scope);
    await vi.advanceTimersByTimeAsync(1999);
    expect(settled).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    await waiter;
    expect(settled.mock.calls[0]?.[0]).toBe(extended);

    throttle(start + 4000);
    await vi.advanceTimersByTimeAsync(1000);
    clearObservedRetryFloor(client, scope, extended);
    const latest = retryFloor(client, scope);
    expect(latest?.retryAt).toBe(start + 4000);
    clearObservedRetryFloor(client, scope, latest);
    expect(retryFloor(client, scope)).toBeUndefined();
  },
);

it('keeps the Retry-After floor when every observer temporarily disables the same key', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const client = new QueryClient();
  const read = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 20_000))
    .mockResolvedValue({ value: 'current' });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const mount = () =>
    renderHook(
      ({ enabled }: { enabled: boolean }) =>
        useAuthorizedQuery({
          identity: { userId: 'fixture-a', authEpoch: 1 },
          key: ['resource'],
          read: enabled ? read : undefined,
        }),
      { wrapper, initialProps: { enabled: true } },
    );
  const first = mount();
  const second = mount();
  await act(async () => {});
  expect(read).toHaveBeenCalledTimes(1);

  first.rerender({ enabled: false });
  second.rerender({ enabled: false });
  expect(first.result.current.state).toEqual({ status: 'loading' });
  expect(
    client
      .getQueryCache()
      .getAll()
      .every(({ state }) => state.data === undefined),
  ).toBe(true);

  first.rerender({ enabled: true });
  second.rerender({ enabled: true });
  await act(async () => {});
  act(() => {
    first.result.current.reload();
    second.result.current.reload();
    window.dispatchEvent(new Event('focus'));
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  });
  await act(() => vi.advanceTimersByTimeAsync(19_999));
  expect(read).toHaveBeenCalledTimes(1);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(read).toHaveBeenCalledTimes(2);
  expect(first.result.current.state).toEqual({ status: 'ready', value: 'current' });
  expect(second.result.current.state).toEqual({ status: 'ready', value: 'current' });
});

it('carries a custom 503 floor between reader modes and starts fresh for a new generation', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const client = new QueryClient();
  const first = vi
    .fn()
    .mockRejectedValue(
      new ApiError(503, 'Owner unavailable', 'agent_owner_unavailable', undefined, 20_000),
    );
  const recovery = vi.fn().mockResolvedValue({ value: 'new generation' });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const hook = renderHook(
    ({ mode, epoch }: { mode: 'initial' | 'paused' | 'recovery'; epoch: number }) =>
      useAuthorizedQuery({
        identity: { userId: 'fixture-a', authEpoch: epoch },
        key: ['environment', mode],
        retryKey: ['environment'],
        read: mode === 'initial' ? first : mode === 'recovery' ? recovery : undefined,
        retryWhen: (error) => error.status === 503 && error.code === 'agent_owner_unavailable',
      }),
    { wrapper, initialProps: { mode: 'initial', epoch: 1 } },
  );
  await act(async () => {});
  hook.rerender({ mode: 'paused', epoch: 1 });
  hook.rerender({ mode: 'recovery', epoch: 1 });
  await act(async () => {});
  expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 503 });
  expect(recovery).not.toHaveBeenCalled();
  hook.rerender({ mode: 'recovery', epoch: 2 });
  await act(async () => {});
  expect(recovery).toHaveBeenCalledTimes(1);
  expect(hook.result.current.state).toEqual({ status: 'ready', value: 'new generation' });
});

async function concurrentReaders() {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const client = new QueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const mount = async (key: string) => {
    let resolve!: (value: { value: string }) => void;
    let reject!: (error: ApiError) => void;
    const pending = new Promise<{ value: string }>((yes, no) => {
      resolve = yes;
      reject = no;
    });
    const read = vi
      .fn<(signal: AbortSignal) => Promise<{ value: string }>>()
      .mockReturnValueOnce(pending)
      .mockResolvedValue({ value: key });
    const hook = renderHook(
      ({ authEpoch }) =>
        useAuthorizedQuery({
          identity: { userId: 'fixture-a', authEpoch },
          key: [key],
          retryKey: ['shared'],
          read,
        }),
      { wrapper, initialProps: { authEpoch: 1 } },
    );
    await act(async () => {});
    expect(read).toHaveBeenCalledOnce();
    return {
      read,
      hook,
      succeed: () => act(async () => resolve({ value: key })),
      fail: (status: number, after?: number) =>
        act(async () => reject(new ApiError(status, 'Busy', undefined, undefined, after))),
    };
  };
  return { first: await mount('detail'), second: await mount('list') };
}

it.each(['success', 'refusal'] as const)(
  'preserves a shared retry floor after an older in-flight %s',
  async (outcome) => {
    const { first, second } = await concurrentReaders();
    await first.fail(429, 20_000);
    if (outcome === 'success') await second.succeed();
    else await second.fail(403);
    await act(async () => first.hook.result.current.reload());
    expect(first.read).toHaveBeenCalledOnce();
    await act(() => vi.advanceTimersByTimeAsync(20_000));
    expect(first.read).toHaveBeenCalledTimes(2);
  },
);

it.each([false, true])(
  'resumes both readers at the longer shared deadline (short response first: %s)',
  async (shortFirst) => {
    const { first, second } = await concurrentReaders();
    if (shortFirst) {
      await second.fail(429, 1000);
      await first.fail(429, 20_000);
    } else {
      await first.fail(429, 20_000);
      await second.fail(429, 1000);
    }
    await act(() => vi.advanceTimersByTimeAsync(19_999));
    expect(first.read).toHaveBeenCalledOnce();
    expect(second.read).toHaveBeenCalledOnce();
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(first.read).toHaveBeenCalledTimes(2);
    expect(second.read).toHaveBeenCalledTimes(2);
  },
);

it('ignores a cancelled older response after an authority generation change', async () => {
  const { first, second } = await concurrentReaders();
  const oldSignal = second.read.mock.calls[0]?.[0];
  await first.fail(429, 20_000);
  second.hook.rerender({ authEpoch: 2 });
  await act(async () => {});
  expect(oldSignal?.aborted).toBe(true);
  await second.fail(429, 50_000);
  expect(second.hook.result.current.state).toEqual({ status: 'ready', value: 'list' });
  await act(() => vi.advanceTimersByTimeAsync(20_000));
  expect(first.read).toHaveBeenCalledTimes(2);
  expect(second.read).toHaveBeenCalledTimes(2);
});

it('keeps the later refusal, the higher failure count and separate scopes', () => {
  vi.useFakeTimers();
  const client = new QueryClient();
  const start = Date.now();
  const later = { retryAt: start + 20_000, failures: 1, httpStatus: 503, transient: true } as const;
  expect(rememberRetryFloor(client, 'shared', later)).toBe(start + 20_000);
  expect(
    rememberRetryFloor(client, 'shared', { retryAt: start + 5000, failures: 3, httpStatus: 429 }),
  ).toBe(start + 20_000);
  expect(
    rememberRetryFloor(client, 'shared', { retryAt: start + 20_000, failures: 2, httpStatus: 429 }),
  ).toBe(start + 20_000);
  expect(retryFloor(client, 'shared')).toEqual({ ...later, failures: 3 });
  expect(retryFloor(client, 'other')).toBeUndefined();
  expect(retryFloor(new QueryClient(), 'shared')).toBeUndefined();

  // A passed floor still counts its failures until the next refusal replaces it.
  vi.advanceTimersByTime(20_000);
  expect(retryFloor(client, 'shared')?.failures).toBe(3);
  const next = { retryAt: start + 21_000, failures: 1, httpStatus: 429 };
  rememberRetryFloor(client, 'shared', next);
  expect(retryFloor(client, 'shared')).toEqual(next);
});

it('does not clear a floor before it passes', () => {
  vi.useFakeTimers();
  const client = new QueryClient();
  rememberRetryFloor(client, 'a', { retryAt: Date.now() + 1000, failures: 1, httpStatus: 429 });
  const floor = retryFloor(client, 'a');
  clearObservedRetryFloor(client, 'a', floor);
  expect(retryFloor(client, 'a')).toBe(floor);
  clearAuthorizedRetries(client);
  expect(retryFloor(client, 'a')).toBeUndefined();
});
