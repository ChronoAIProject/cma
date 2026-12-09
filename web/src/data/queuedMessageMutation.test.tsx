import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useQueuedMessageMutation } from './queuedMessageMutation';

it('keeps the queue edit pending through a failure and leaves retry to the caller', async () => {
  const request = { id: 'fixture', text: 'Original text' };
  let fail!: (error: Error) => void;
  const change = vi
    .fn<(input: typeof request) => Promise<void>>()
    .mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          fail = reject;
        }),
    )
    .mockResolvedValueOnce(undefined);
  const { result } = renderHook(() => useQueuedMessageMutation(change));
  expect(result.current.isPending).toBe(false);
  act(() => result.current.mutate(request));
  await waitFor(() => expect(result.current.isPending).toBe(true));
  await act(async () => fail(new ApiError(503, 'Try again')));
  await waitFor(() => expect(result.current.isError).toBe(true));
  expect(change).toHaveBeenCalledOnce();
  await act(async () => {
    await result.current.mutateAsync(request);
  });
  await waitFor(() => expect(result.current.isSuccess).toBe(true));
  expect(change.mock.calls).toEqual([[request], [request]]);
});
