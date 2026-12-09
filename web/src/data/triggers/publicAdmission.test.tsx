import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { publicClient } from '../../test/public';
import { usePublicAdmissionMutation } from './publicAdmission';

it('skips an aborted admission and leaves a transient failure for an explicit retry', async () => {
  const client = publicClient();
  const owner = 'visitor';
  const stop = new AbortController();
  stop.abort();
  const settle = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(503, 'Retry'))
    .mockResolvedValueOnce(undefined);
  const { result } = renderHook(usePublicAdmissionMutation);
  await act(async () => {
    await result.current.mutateAsync({ owner, client, signal: stop.signal, settle });
  });
  expect(settle).not.toHaveBeenCalled();
  const input = { owner, client, signal: new AbortController().signal, settle };
  await act(async () => {
    await expect(result.current.mutateAsync(input)).rejects.toMatchObject({ status: 503 });
  });
  expect(settle).toHaveBeenCalledOnce();
  await act(async () => {
    await result.current.mutateAsync(input);
  });
  await waitFor(() => expect(result.current.isSuccess).toBe(true));
  expect(settle).toHaveBeenCalledTimes(2);
});
