import { ApiError } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { renderHookWithQueryClient as renderHook } from '../test/query';
import { QueryAuthorityEpoch } from './queryIdentity';
import { useResourceMutations } from './resourceMutations';

it('tracks separate commands and surfaces denial without automatic replay', async () => {
  const hook = renderHook(useResourceMutations);
  let finish!: (value: string) => void;
  const send = vi
    .fn<(signal: AbortSignal) => Promise<string>>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockRejectedValueOnce(new ApiError(403, 'Denied'));
  const first = hook.result.current.start('first', send);
  await waitFor(() => expect(hook.result.current.operation).toBe('first'));
  let rejection!: PromiseLike<unknown>;
  await act(async () => {
    rejection = expect(hook.result.current.start('second', send).result).rejects.toMatchObject({
      status: 403,
    });
    await rejection;
  });
  expect(send).toHaveBeenCalledTimes(2);
  expect(hook.result.current.operation).toBe('first');
  await act(async () => finish('saved'));
  await expect(first.result).resolves.toBe('saved');
  await waitFor(() => expect(hook.result.current.operation).toBeUndefined());
});

it('retires a pending operation when authority changes and suppresses its late response', async () => {
  let epoch = 0;
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>
  );
  const hook = renderHook(useResourceMutations, { wrapper });
  let finish!: (value: string) => void;
  const send = vi
    .fn<(signal: AbortSignal) => Promise<string>>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce('current');
  const former = hook.result.current.start('former', send);
  const aborted = expect(former.result).rejects.toMatchObject({ name: 'AbortError' });
  await waitFor(() => expect(hook.result.current.operation).toBe('former'));
  epoch = 1;
  hook.rerender();
  expect(former.signal.aborted).toBe(true);
  await act(async () => finish('late'));
  await aborted;
  await act(async () => {
    await expect(hook.result.current.start('current', send).result).resolves.toBe('current');
  });
  await waitFor(() => expect(hook.result.current.operation).toBeUndefined());
});
