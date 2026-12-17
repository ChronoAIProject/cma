import { ApiError } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { QueryClient } from '@tanstack/react-query';
import { startConnectionRead } from './transientRead';

const scope = { owner: 'viewer-a', epoch: 4 };

it('runs only on explicit request and retries with a separate empty result', async () => {
  const client = new QueryClient();
  const read = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockResolvedValueOnce([]);
  expect(read).not.toHaveBeenCalled();
  await expect(startConnectionRead(client, read, scope).result).rejects.toMatchObject({
    status: 503,
  });
  expect(read).toHaveBeenCalledOnce();
  await expect(startConnectionRead(client, read, scope).result).resolves.toEqual([]);
  expect(read).toHaveBeenCalledTimes(2);
});

it('aborts only the cancelled check and ignores its late result', async () => {
  const client = new QueryClient();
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
  const previous = startConnectionRead(client, reads, scope);
  const cancelled = expect(previous.result).rejects.toMatchObject({ name: 'AbortError' });
  await waitFor(() => expect(reads).toHaveBeenCalledOnce());
  const current = startConnectionRead(client, reads, scope);
  act(previous.cancel);
  expect(previous.cancelled).toBe(true);
  expect(reads.mock.calls[0]?.[0].aborted).toBe(true);
  await act(async () => finish('late'));
  await cancelled;
  await expect(current.result).resolves.toBe('current');
  expect(current.cancelled).toBe(false);
});

it('keys a personal connection check by the viewer and authorization epoch', async () => {
  const client = new QueryClient();
  let resolve!: (value: string) => void;
  const pending = new Promise<string>((finish) => {
    resolve = finish;
  });
  const request = startConnectionRead(client, () => pending, scope);
  try {
    expect(client.getQueryCache().getAll()[0]?.queryKey.slice(0, 2)).toEqual(['viewer-a', 4]);
  } finally {
    resolve('ready');
    await request.result;
  }
});
