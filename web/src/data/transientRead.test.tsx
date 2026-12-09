import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useTransientRead } from './transientRead';

it('retries only when the caller starts another read and treats empty as success', async () => {
  const { result } = renderHook(useTransientRead);
  const load = vi
    .fn<(signal: AbortSignal) => Promise<string[]>>()
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockResolvedValueOnce([])
    .mockRejectedValueOnce(new ApiError(403, 'Denied'));
  expect(load).not.toHaveBeenCalled();
  await expect(result.current('owner', load).result).rejects.toMatchObject({ status: 503 });
  expect(load).toHaveBeenCalledTimes(1);
  await expect(result.current('owner', load).result).resolves.toEqual([]);
  await expect(result.current('owner', load).result).rejects.toMatchObject({ status: 403 });
  expect(load).toHaveBeenCalledTimes(3);
});

it('cancels one request without sharing its late reply with another read', async () => {
  const { result } = renderHook(useTransientRead);
  let finish!: (value: string) => void;
  const load = vi
    .fn<(signal: AbortSignal) => Promise<string>>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce('Current');
  const old = result.current('former', load);
  const rejected = expect(old.result).rejects.toBeDefined();
  await waitFor(() => expect(load).toHaveBeenCalledOnce());
  act(old.cancel);
  expect(load.mock.calls[0]?.[0].aborted).toBe(true);
  await act(async () => finish('Late'));
  await rejected;
  await expect(result.current('current', load).result).resolves.toBe('Current');
  expect(load).toHaveBeenCalledTimes(2);
});
