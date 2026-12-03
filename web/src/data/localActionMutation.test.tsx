import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useLocalActionMutation } from './localActionMutation';
import { deferred } from './testing/deferred.test-support';

it.each([403, 503])(
  'starts each explicit action synchronously and settles after HTTP %i',
  async (status) => {
    const pending = deferred<void>();
    const send = vi.fn(() => pending.promise);
    const hook = renderHook(() => useLocalActionMutation());

    expect(hook.result.current.isPending).toBe(false);
    act(() => {
      hook.result.current.run(send);
      expect(send).toHaveBeenCalledTimes(1);
    });
    await waitFor(() => expect(hook.result.current.isPending).toBe(true));
    await act(async () => pending.reject(new ApiError(status, 'Fixture refusal')));
    await waitFor(() => expect(hook.result.current.isPending).toBe(false));
    expect(send).toHaveBeenCalledTimes(1);

    const retry = deferred<void>();
    act(() => hook.result.current.run(() => retry.promise));
    await waitFor(() => expect(hook.result.current.isPending).toBe(true));
    await act(async () => retry.resolve());
    await waitFor(() => expect(hook.result.current.isPending).toBe(false));
  },
);

it('keeps a replacement action pending when an unmounted action settles late', async () => {
  const earlier = deferred<void>();
  const current = deferred<void>();
  const first = renderHook(() => useLocalActionMutation());
  act(() => first.result.current.run(() => earlier.promise));
  await waitFor(() => expect(first.result.current.isPending).toBe(true));
  first.unmount();

  const second = renderHook(() => useLocalActionMutation());
  expect(second.result.current.isPending).toBe(false);
  act(() => second.result.current.run(() => current.promise));
  await waitFor(() => expect(second.result.current.isPending).toBe(true));

  await act(async () => earlier.resolve());
  expect(second.result.current.isPending).toBe(true);
  await act(async () => current.resolve());
  await waitFor(() => expect(second.result.current.isPending).toBe(false));
});
