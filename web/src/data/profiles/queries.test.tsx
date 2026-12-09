import { act, render, renderHook, screen, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { useProfilePages as usePickerPages } from '../profileReads';
import { createQueryClient } from '../queryClient';
import { QueryAuthorityEpoch } from '../queryIdentity';
import { useProfileRead, useProfilePages, useProfileScope } from './queries';

it('uses the same authority prefix for picker and profile catalogue pages', async () => {
  const cache = createQueryClient();
  const source = {};
  const browse = vi.fn().mockResolvedValue({ items: [{ id: 'catalogue' }] });
  const pick = vi.fn().mockResolvedValue({ items: [{ id: 'picker' }] });
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>
      <QueryAuthorityEpoch value={7}>{children}</QueryAuthorityEpoch>
    </QueryClientProvider>
  );
  const { result } = renderHook(
    () => ({
      catalogue: useProfilePages(source, ['owned', 'agent'], browse),
      picker: usePickerPages(undefined, source, ['owned', 'agent'], pick),
      listKey: useProfileScope().listKey,
    }),
    { wrapper },
  );
  await waitFor(() => {
    expect(result.current.catalogue.items).toEqual([{ id: 'catalogue' }]);
    expect(result.current.picker.items).toEqual([{ id: 'picker' }]);
  });
  expect(
    cache.getQueryCache().findAll({ queryKey: [null, 7, { lifetime: null }, 'profiles'] }),
  ).toHaveLength(2);
  browse.mockResolvedValue({ items: [{ id: 'updated catalogue' }] });
  await act(() => cache.invalidateQueries({ queryKey: result.current.listKey }));
  await waitFor(() =>
    expect(result.current.catalogue.items).toEqual([{ id: 'updated catalogue' }]),
  );
  expect(result.current.picker.items).toEqual([{ id: 'picker' }]);
  expect(pick).toHaveBeenCalledOnce();
});

it('withdraws an earlier profile read immediately when the authority epoch changes', async () => {
  const client = {};
  const cache = createQueryClient();
  let resolveOld!: (name: string) => void;
  const read = vi.fn<(signal: AbortSignal) => Promise<string>>();
  read.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        resolveOld = resolve;
      }),
  );
  read.mockResolvedValueOnce('current revision');

  function View() {
    const { value } = useProfileRead(client, ['revision'], read);
    return <p>{value ?? 'Checking access'}</p>;
  }

  function renderEpoch(epoch: number) {
    return (
      <QueryClientProvider client={cache}>
        <QueryAuthorityEpoch value={epoch}>
          <View />
        </QueryAuthorityEpoch>
      </QueryClientProvider>
    );
  }

  const { rerender } = render(renderEpoch(0));
  await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
  rerender(renderEpoch(1));
  expect(await screen.findByText('current revision')).toBeInTheDocument();
  expect(read.mock.calls[0]?.[0].aborted).toBe(true);
  await act(async () => resolveOld('earlier revision'));
  expect(screen.queryByText('earlier revision')).not.toBeInTheDocument();
});

it('invalidates current catalogue lists across sources while excluding other epochs and detail reads', async () => {
  const client = {};
  const secondSource = {};
  const cache = createQueryClient();
  const list = vi
    .fn()
    .mockResolvedValueOnce({ items: [{ id: 'before' }] })
    .mockResolvedValueOnce({ items: [{ id: 'after' }] });
  const otherList = vi.fn(async () => ({ items: [{ id: 'other source' }] }));
  const olderList = vi.fn(async () => ({ items: [{ id: 'other epoch' }] }));
  const read = vi.fn(async () => 'profile detail');

  function View() {
    const { listKey } = useProfileScope();
    const { items } = useProfilePages(client, ['owned', 'agent'], list);
    const { items: second } = useProfilePages(secondSource, ['owned', 'agent'], otherList);
    useProfileRead(client, ['detail', 'profile'], read);
    return (
      <>
        <p>{items.map(({ id }) => id).join(' ')}</p>
        <p>{second.map(({ id }) => id).join(' ')}</p>
        <button onClick={() => void cache.invalidateQueries({ queryKey: listKey })}>
          Refresh lists
        </button>
      </>
    );
  }

  function OtherEpoch() {
    useProfilePages(client, ['owned', 'agent'], olderList);
    return null;
  }

  render(
    <QueryClientProvider client={cache}>
      <View />
      <QueryAuthorityEpoch value={1}>
        <OtherEpoch />
      </QueryAuthorityEpoch>
    </QueryClientProvider>,
  );
  expect(await screen.findByText('before')).toBeInTheDocument();
  expect(await screen.findByText('other source')).toBeInTheDocument();
  act(() => screen.getByRole('button', { name: 'Refresh lists' }).click());
  expect(await screen.findByText('after')).toBeInTheDocument();
  expect(screen.queryByText('before')).not.toBeInTheDocument();
  expect(otherList).toHaveBeenCalledTimes(2);
  expect(read).toHaveBeenCalledTimes(1);
  expect(olderList).toHaveBeenCalledTimes(1);
});

function useResourcePages(
  ...[source, key, request]: Parameters<typeof useProfilePages<{ id: string }>>
) {
  const { retry, ...pages } = usePickerPages(undefined, source, key, request);
  return { ...pages, reload: retry, hasMore: pages.next };
}

it.each([
  { family: 'catalogue', usePages: useProfilePages<{ id: string }> },
  { family: 'picker', usePages: useResourcePages },
])(
  '$family rejects a cursor cycle and retries the same cursor with earlier pages intact',
  async ({ usePages }) => {
    const client = {};
    const cache = createQueryClient();
    const cursor = 'next';
    const request = vi
      .fn()
      .mockResolvedValueOnce({ items: [{ id: 'first' }], next: cursor })
      .mockResolvedValueOnce({ items: [{ id: 'discarded' }], next: cursor })
      .mockResolvedValueOnce({ items: [{ id: 'first' }, { id: 'last' }] });
    function View() {
      const result = usePages(client, ['fixture'], request);
      return (
        <>
          <p>{result.items.map(({ id }) => id).join(' ')}</p>
          {result.error ? <p role="alert">Continuation failed</p> : null}
          <button onClick={result.more} disabled={!result.hasMore}>
            More
          </button>
          <button onClick={result.reload}>Reload</button>
        </>
      );
    }
    render(
      <QueryClientProvider client={cache}>
        <View />
      </QueryClientProvider>,
    );
    await screen.findByText('first');
    act(() => screen.getByRole('button', { name: 'More' }).click());
    await screen.findByRole('alert');
    expect(screen.getByText('first')).toBeVisible();
    expect(screen.queryByText(/discarded/)).not.toBeInTheDocument();
    act(() => screen.getByRole('button', { name: 'Reload' }).click());
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
    expect(await screen.findByText('first last')).toBeVisible();
    expect(screen.getByRole('button', { name: 'More' })).toBeDisabled();
    expect(request.mock.calls.map(([after]) => after)).toEqual([undefined, cursor, cursor]);
  },
);
