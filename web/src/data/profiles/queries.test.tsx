import { act, render, screen, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { expect, it, vi } from 'vitest';
import { createQueryClient } from '../queryClient';
import { QueryAuthorityEpoch } from '../queryIdentity';
import { useProfileRead, useProfilePages } from './queries';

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

it('refreshes an active owner catalogue after its list is invalidated', async () => {
  const client = {};
  const cache = createQueryClient();
  const list = vi
    .fn()
    .mockResolvedValueOnce({ items: [{ id: 'before' }] })
    .mockResolvedValueOnce({ items: [{ id: 'after' }] });

  function View() {
    const { items } = useProfilePages(client, ['owned', 'agent'], list);
    return <p>{items.map(({ id }) => id).join(' ')}</p>;
  }

  render(
    <QueryClientProvider client={cache}>
      <View />
    </QueryClientProvider>,
  );
  expect(await screen.findByText('before')).toBeInTheDocument();
  await act(() => cache.invalidateQueries({ queryKey: ['profiles', null, 0, 'list'] }));
  expect(await screen.findByText('after')).toBeInTheDocument();
  expect(screen.queryByText('before')).not.toBeInTheDocument();
});

it('retains a page during a failed continuation and retries the same cursor', async () => {
  const client = {};
  const cache = createQueryClient();
  const cursor = 'next';
  const request = vi
    .fn()
    .mockResolvedValueOnce({ items: [{ id: 'first' }], next: cursor })
    .mockRejectedValueOnce(new Error('Fixture unavailable'))
    .mockResolvedValueOnce({ items: [] });
  function View() {
    const result = useProfilePages(client, ['fixture'], request);
    return (
      <>
        <p>{result.items.map(({ id }) => id).join(' ')}</p>
        {result.error ? <p role="alert">Continuation failed</p> : null}
        <button onClick={result.more}>More</button>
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
  act(() => screen.getByRole('button', { name: 'Reload' }).click());
  await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  expect(screen.getByText('first')).toBeVisible();
  expect(request.mock.calls.map(([after]) => after)).toEqual([undefined, cursor, cursor]);
});
