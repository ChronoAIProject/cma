import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { startConnectionRead, useConnectionReadClient } from './transientRead';

it('runs only on explicit request and retries with a separate empty result', async () => {
  const { result } = renderHook(useConnectionReadClient);
  const read = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockResolvedValueOnce([]);
  expect(read).not.toHaveBeenCalled();
  await expect(startConnectionRead(result.current, read).result).rejects.toMatchObject({
    status: 503,
  });
  expect(read).toHaveBeenCalledOnce();
  await expect(startConnectionRead(result.current, read).result).resolves.toEqual([]);
  expect(read).toHaveBeenCalledTimes(2);
});

it('aborts only the cancelled check and ignores its late result', async () => {
  const { result } = renderHook(useConnectionReadClient);
  let finish!: (value: string) => void;
  const reads = vi
    .fn<(signal: AbortSignal) => Promise<string>>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce('current');
  const previous = startConnectionRead(result.current, reads);
  const cancelled = expect(previous.result).rejects.toMatchObject({ name: 'AbortError' });
  await waitFor(() => expect(reads).toHaveBeenCalledOnce());
  const current = startConnectionRead(result.current, reads);
  act(previous.cancel);
  expect(previous.cancelled).toBe(true);
  expect(reads.mock.calls[0]?.[0].aborted).toBe(true);
  await act(async () => finish('late'));
  await cancelled;
  await expect(current.result).resolves.toBe('current');
  expect(current.cancelled).toBe(false);
});
