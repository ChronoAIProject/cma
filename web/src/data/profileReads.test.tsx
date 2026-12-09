import { ApiError } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { useProfilePages, useProfileRead } from './profileReads';
import { createQueryClient } from './queryClient';
import { deferred } from './testing/deferred.test-support';

it('keeps the current profile during refresh, surfaces refusal, and retries explicitly', async () => {
  const pending = deferred<string>();
  const read = vi
    .fn<(signal: AbortSignal) => Promise<string>>()
    .mockResolvedValueOnce('original profile')
    .mockReturnValueOnce(pending.promise)
    .mockRejectedValueOnce(new ApiError(503, 'Temporarily unavailable'))
    .mockResolvedValueOnce('current profile');
  const source = {};
  const { result } = renderHook(() => useProfileRead('owner', source, ['profile'], read));
  expect(result.current).toMatchObject({ data: undefined, fetching: true });
  await waitFor(() => expect(result.current.data).toBe('original profile'));
  act(() => result.current.retry());
  await waitFor(() => expect(result.current.fetching).toBe(true));
  expect(result.current.data).toBe('original profile');
  await act(async () => pending.resolve('refreshed profile'));
  await waitFor(() => expect(result.current.data).toBe('refreshed profile'));
  act(() => result.current.retry());
  await waitFor(() => expect(result.current.error?.message).toBe('Temporarily unavailable'));
  act(() => result.current.retry());
  await waitFor(() => expect(result.current.data).toBe('current profile'));
  expect(read).toHaveBeenCalledTimes(4);
});

it('withdraws a retained profile on account change and rejects access without an automatic retry', async () => {
  const read = vi
    .fn<(signal: AbortSignal) => Promise<string>>()
    .mockResolvedValueOnce('former')
    .mockRejectedValueOnce(new ApiError(403, 'No profile access'));
  const source = {};
  const hook = renderHook(({ owner }) => useProfileRead(owner, source, ['profile'], read), {
    initialProps: { owner: 'former' },
  });
  await waitFor(() => expect(hook.result.current.data).toBe('former'));
  hook.rerender({ owner: 'current' });
  expect(hook.result.current.data).toBeUndefined();
  await waitFor(() => expect(hook.result.current.error?.message).toBe('No profile access'));
  expect(read).toHaveBeenCalledTimes(2);
});

it('loads empty results and cancels a late page when the last observer unmounts', async () => {
  const late = deferred<{ items: { id: string }[] }>();
  const list = vi
    .fn<(cursor: string | undefined, signal: AbortSignal) => Promise<{ items: { id: string }[] }>>()
    .mockReturnValueOnce(late.promise)
    .mockResolvedValueOnce({ items: [] });
  const source = {};
  const cache = createQueryClient();
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>{children}</QueryClientProvider>
  );
  const mount = () =>
    renderHook(() => useProfilePages('owner', source, ['profiles'], list), { wrapper });
  const pending = mount();
  expect(pending.result.current.loading).toBe(true);
  await waitFor(() => expect(list).toHaveBeenCalledOnce());
  pending.unmount();
  expect(list.mock.calls[0]?.[1].aborted).toBe(true);
  await act(async () => late.resolve({ items: [{ id: 'late' }] }));
  const current = mount();
  await waitFor(() =>
    expect(current.result.current).toMatchObject({ items: [], loading: false, next: false }),
  );
  expect(list.mock.calls.map(([cursor]) => cursor)).toEqual([undefined, undefined]);
});
