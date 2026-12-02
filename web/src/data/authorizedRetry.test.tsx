import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { useAuthorizedQuery } from './useAuthorizedQuery';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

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
    document.dispatchEvent(new Event('visibilitychange'));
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
