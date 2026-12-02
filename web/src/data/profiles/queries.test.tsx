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
