import { ApiError } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { operatorFailure } from '../operator/failure';
import { useOperatorRecords } from './operatorRecords';
import { createQueryClient } from './queryClient';
import { QueryIdentity, type QueryAuthority } from './queryIdentity';
import { deferred } from './testing/deferred.test-support';

type Page = { items: string[]; next?: string };
type Read = (cursor: string | undefined, signal: AbortSignal) => Promise<Page>;

function records(load: Read) {
  const cache = createQueryClient();
  const source = {};
  let authority: QueryAuthority = { epoch: 0, ready: true, canRead: () => true };
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>
      <QueryIdentity value={authority}>{children}</QueryIdentity>
    </QueryClientProvider>
  );
  const hook = renderHook(() => useOperatorRecords(source, ['records'], load, operatorFailure), {
    wrapper,
  });
  return {
    ...hook,
    changeAccount() {
      authority = { ...authority, epoch: 1 };
      hook.rerender();
    },
  };
}

it('loads a page, retains it in a pending refresh and recovers a transient refusal to an empty result', async () => {
  const refresh = deferred<Page>();
  const read = vi
    .fn<Read>()
    .mockResolvedValueOnce({ items: ['first'], next: 'more' })
    .mockReturnValueOnce(refresh.promise)
    .mockRejectedValueOnce(new ApiError(503, 'Try again'))
    .mockResolvedValueOnce({ items: [] });
  const { result } = records(read);
  expect(result.current).toMatchObject({ loading: true, page: undefined });
  await waitFor(() => expect(result.current.page?.items).toEqual(['first']));

  act(() => {
    void result.current.refresh();
  });
  await waitFor(() => expect(result.current.loading).toBe(true));
  expect(result.current.page?.items).toEqual(['first']);
  await act(async () => refresh.resolve({ items: ['refreshed'] }));
  await waitFor(() => expect(result.current.page?.items).toEqual(['refreshed']));
  await act(async () => {
    expect(await result.current.refresh()).toMatchObject({ kind: 'rejected' });
  });
  await waitFor(() => expect(result.current.error?.message).toBe('Try again'));
  await act(async () => {
    expect(await result.current.refresh()).toMatchObject({ kind: 'succeeded' });
  });
  await waitFor(() => expect(result.current.page?.items).toEqual([]));
  expect(read.mock.calls.map(([cursor]) => cursor)).toEqual([
    undefined,
    undefined,
    undefined,
    undefined,
  ]);
});

it('clears results on an authority change and does not retry a permanent denial automatically', async () => {
  const fresh = deferred<Page>();
  const load = vi
    .fn<Read>()
    .mockResolvedValueOnce({ items: ['original account'], next: 'private-cursor' })
    .mockReturnValueOnce(fresh.promise);
  const hook = records(load);
  await waitFor(() => expect(hook.result.current.page?.items).toEqual(['original account']));
  hook.changeAccount();
  expect(hook.result.current).toMatchObject({ page: undefined, loading: true, next: undefined });
  await act(async () => fresh.reject(new ApiError(403, 'Forbidden', 'forbidden')));
  await waitFor(() => expect(hook.result.current.error?.code).toBe('forbidden'));
  expect(load).toHaveBeenCalledTimes(2);
});

it('aborts on unmount and starts a fresh read after an ignored late reply', async () => {
  const late = deferred<Page>();
  const read = vi.fn<Read>().mockReturnValueOnce(late.promise).mockResolvedValueOnce({ items: [] });
  const old = records(read);
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  old.unmount();
  expect(read.mock.calls[0]?.[1].aborted).toBe(true);
  await act(async () => late.resolve({ items: ['late'] }));
  const next = records(read);
  await waitFor(() => expect(next.result.current.page?.items).toEqual([]));
  expect(read).toHaveBeenCalledTimes(2);
});
