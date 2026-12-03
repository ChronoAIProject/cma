import { ApiError } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { publisherFixture } from '../trigger-publisher/fixtures';
import { usePublisherPages, usePublisherRead } from './publisherReads';
import { createQueryClient } from './queryClient';
import { QueryAuthorityEpoch, QueryIdentityReady } from './queryIdentity';
import { deferred } from './testing/deferred.test-support';

it('keeps a publisher read during refresh and clears it at the next authority epoch', async () => {
  const { client } = publisherFixture();
  const cache = createQueryClient();
  let epoch = 0;
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>
      <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>
    </QueryClientProvider>
  );
  const refresh = deferred<string>();
  const read = vi
    .fn<(signal: AbortSignal) => Promise<string>>()
    .mockResolvedValueOnce('existing')
    .mockReturnValueOnce(refresh.promise)
    .mockRejectedValueOnce(new ApiError(403, 'Publisher access denied'));
  const hook = renderHook(() => usePublisherRead(client, ['draft'], read), { wrapper });
  expect(hook.result.current).toMatchObject({ data: undefined, failed: false });
  await waitFor(() => expect(hook.result.current.data).toBe('existing'));
  act(() => {
    void cache.invalidateQueries();
  });
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  expect(hook.result.current.data).toBe('existing');

  epoch = 1;
  hook.rerender();
  expect(hook.result.current.data).toBeUndefined();
  expect(read.mock.calls[1]?.[0].aborted).toBe(true);
  await act(async () => refresh.resolve('former account'));
  await waitFor(() => expect(hook.result.current).toMatchObject({ data: undefined, failed: true }));
  expect(read).toHaveBeenCalledTimes(3);
});

it('keeps the first page on a transient continuation failure and deduplicates the retry result', async () => {
  const { client } = publisherFixture();
  const read = vi
    .fn<
      (
        cursor: string | undefined,
        signal: AbortSignal,
      ) => Promise<{ items: string[]; next?: string }>
    >()
    .mockResolvedValueOnce({ items: ['first'], next: 'next' })
    .mockRejectedValueOnce(new ApiError(503, 'Try again'))
    .mockResolvedValueOnce({ items: ['first', 'second'] });
  const { result } = renderHook(() => usePublisherPages(client, ['pages'], read, (item) => item));
  expect(result.current).toMatchObject({ loading: true, items: [] });
  await waitFor(() => expect(result.current.items).toEqual(['first']));
  await act(async () => {
    await result.current.more();
  });
  await waitFor(() => expect(result.current.failedMore).toBe(true));
  expect(result.current.items).toEqual(['first']);
  await act(async () => {
    await result.current.more();
  });
  await waitFor(() =>
    expect(result.current).toMatchObject({
      items: ['first', 'second'],
      hasMore: false,
      failed: false,
    }),
  );
  expect(read.mock.calls.map(([cursor]) => cursor)).toEqual([undefined, 'next', 'next']);
});

it('cancels the last observed page and ignores its late result after unmount', async () => {
  const { client } = publisherFixture();
  const cache = createQueryClient();
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>{children}</QueryClientProvider>
  );
  const late = deferred<{ items: string[] }>();
  const read = vi
    .fn<(cursor: string | undefined, signal: AbortSignal) => Promise<{ items: string[] }>>()
    .mockReturnValueOnce(late.promise)
    .mockResolvedValueOnce({ items: [] });
  const mount = () =>
    renderHook(() => usePublisherPages(client, ['pages'], read, (item) => item), { wrapper });
  const former = mount();
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  former.unmount();
  expect(read.mock.calls[0]?.[1].aborted).toBe(true);
  await act(async () => late.resolve({ items: ['late'] }));
  const current = mount();
  await waitFor(() => expect(current.result.current).toMatchObject({ items: [], loading: false }));
  expect(read).toHaveBeenCalledTimes(2);
});

it.each(['second-page', 'third-page'])(
  'rejects a continuation returning cursor %s and retries the same page',
  async (next) => {
    const { client } = publisherFixture();
    const read = vi
      .fn<
        (
          cursor: string | undefined,
          signal: AbortSignal,
        ) => Promise<{ items: string[]; next?: string }>
      >()
      .mockResolvedValueOnce({ items: ['first'], next: 'second-page' })
      .mockResolvedValueOnce({ items: ['second'], next: 'third-page' })
      .mockResolvedValueOnce({ items: ['discarded'], next })
      .mockResolvedValueOnce({ items: ['third'] });
    const { result } = renderHook(() => usePublisherPages(client, ['pages'], read, (item) => item));
    await waitFor(() => expect(result.current.items).toEqual(['first']));
    await act(async () => {
      await result.current.more();
    });
    await waitFor(() => expect(result.current.items).toEqual(['first', 'second']));
    await act(async () => {
      await result.current.more();
    });
    await waitFor(() => expect(result.current.failedMore).toBe(true));
    await waitFor(() => expect(result.current.items).toEqual(['first', 'second']));
    await act(async () => {
      await result.current.more();
    });
    await waitFor(() => expect(result.current.items).toEqual(['first', 'second', 'third']));
    expect(result.current.hasMore).toBe(false);
    expect(read.mock.calls.map(([cursor]) => cursor)).toEqual([
      undefined,
      'second-page',
      'third-page',
      'third-page',
    ]);
  },
);

it('pauses a publisher document read until authorization and cancels it on a pause', async () => {
  const { client } = publisherFixture();
  const pending = deferred<string>();
  const read = vi
    .fn<(signal: AbortSignal) => Promise<string>>()
    .mockReturnValueOnce(pending.promise)
    .mockResolvedValueOnce('current');
  let ready = false;
  let epoch = 0;
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryIdentityReady value={ready}>
      <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>
    </QueryIdentityReady>
  );
  const hook = renderHook(() => usePublisherRead(client, ['draft'], read), { wrapper });
  expect(read).not.toHaveBeenCalled();
  ready = true;
  hook.rerender();
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  ready = false;
  epoch++;
  hook.rerender();
  expect(read.mock.calls[0]?.[0].aborted).toBe(true);
  await act(async () => pending.resolve('former'));
  expect(hook.result.current.data).toBeUndefined();
  ready = true;
  hook.rerender();
  await waitFor(() => expect(hook.result.current.data).toBe('current'));
});

it('clears a former list for a refused new owner and reads again on explicit retry', async () => {
  const { client } = publisherFixture();
  const fetchPage = vi
    .fn<(cursor: string | undefined, signal: AbortSignal) => Promise<{ items: string[] }>>()
    .mockResolvedValueOnce({ items: ['first'] })
    .mockRejectedValueOnce(new ApiError(403, 'Publisher access denied'))
    .mockResolvedValueOnce({ items: [] });
  const hook = renderHook(
    ({ owner, attempt }) =>
      usePublisherPages(client, ['list', owner, attempt], fetchPage, (item) => item),
    { initialProps: { owner: 'first', attempt: 0 } },
  );
  await waitFor(() => expect(hook.result.current.items).toEqual(['first']));
  hook.rerender({ owner: 'second', attempt: 0 });
  expect(hook.result.current.items).toEqual([]);
  await waitFor(() => expect(hook.result.current.failed).toBe(true));
  expect(hook.result.current.items).toEqual([]);
  hook.rerender({ owner: 'second', attempt: 1 });
  await waitFor(() =>
    expect(hook.result.current).toMatchObject({ items: [], failed: false, loading: false }),
  );
  expect(fetchPage).toHaveBeenCalledTimes(3);
});

it('accepts a cursor from the cached pages when the refreshed traversal has not used it', async () => {
  const { client } = publisherFixture();
  const cache = createQueryClient();
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>{children}</QueryClientProvider>
  );
  const read = vi
    .fn<(cursor: string | undefined) => Promise<{ items: string[]; next?: string }>>()
    .mockResolvedValueOnce({ items: ['old first'], next: 'a' })
    .mockResolvedValueOnce({ items: ['old second'], next: 'b' })
    .mockResolvedValueOnce({ items: ['old third'] })
    .mockResolvedValueOnce({ items: ['new first'], next: 'new' })
    .mockResolvedValueOnce({ items: ['new second'], next: 'a' })
    .mockResolvedValueOnce({ items: ['new third'] });
  const { result } = renderHook(() => usePublisherPages(client, ['pages'], read, (item) => item), {
    wrapper,
  });

  await waitFor(() => expect(result.current.items).toEqual(['old first']));
  await act(async () => {
    await result.current.more();
  });
  await waitFor(() => expect(result.current.items).toHaveLength(2));
  await act(async () => {
    await result.current.more();
  });
  await waitFor(() => expect(result.current.items).toHaveLength(3));

  await act(async () => {
    await cache.invalidateQueries();
  });
  await waitFor(() => expect(result.current.loading).toBe(false));
  expect(result.current).toMatchObject({
    failed: false,
    hasMore: false,
    items: ['new first', 'new second', 'new third'],
  });
  expect(read.mock.calls.map(([cursor]) => cursor)).toEqual([
    undefined,
    'a',
    'b',
    undefined,
    'new',
    'a',
  ]);
});
