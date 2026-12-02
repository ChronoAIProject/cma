import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { useBootstrapMutation } from './bootstrapMutation';
import { QueryIdentityReady } from './queryIdentity';
import { deferred } from './testing/deferred.test-support';

function UnverifiedSession({ children }: { children: ReactNode }) {
  return <QueryIdentityReady value={false}>{children}</QueryIdentityReady>;
}

it.each([403, 503])(
  'reports HTTP %i once and allows an explicit retry during bootstrap',
  async (status) => {
    const pending = deferred<string | undefined>();
    const refusal = new ApiError(status, 'Fixture refusal');
    const send = vi.fn(() => pending.promise);
    const hook = renderHook(() => useBootstrapMutation<string | undefined>(), {
      wrapper: UnverifiedSession,
    });

    expect(hook.result.current.isIdle).toBe(true);
    let result!: Promise<string | undefined>;
    await act(async () => {
      result = hook.result.current.mutateAsync(send);
    });
    const rejected = expect(result).rejects.toBe(refusal);
    await waitFor(() => expect(hook.result.current.isPending).toBe(true));
    await act(async () => {
      pending.reject(refusal);
      await rejected;
    });
    await waitFor(() => expect(hook.result.current.error).toBe(refusal));
    expect(send).toHaveBeenCalledTimes(1);

    await act(async () => {
      await expect(hook.result.current.mutateAsync(async () => undefined)).resolves.toBeUndefined();
    });
    await waitFor(() => expect(hook.result.current.isSuccess).toBe(true));
    expect(hook.result.current.data).toBeUndefined();
  },
);

it('settles an admitted command for its caller after the observer unmounts', async () => {
  const pending = deferred<string>();
  const send = vi.fn(() => pending.promise);
  const publish = vi.fn();
  const hook = renderHook(() => useBootstrapMutation<string>());
  let result!: Promise<string>;
  await act(async () => {
    result = hook.result.current.mutateAsync(send, { onSuccess: publish });
  });
  await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
  hook.unmount();

  await act(async () => {
    pending.resolve('fixture receipt');
    await expect(result).resolves.toBe('fixture receipt');
  });
  expect(publish).not.toHaveBeenCalled();
  const fresh = renderHook(() => useBootstrapMutation<string>());
  expect(fresh.result.current.isIdle).toBe(true);
  expect(fresh.result.current.data).toBeUndefined();
});
