import { act, render, screen, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { expect, it, vi } from 'vitest';
import { useProfilePages, useProfileRead } from '../profileReads';
import { createQueryClient } from '../queryClient';
import { QueryAuthorityEpoch } from '../queryIdentity';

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
    const { data } = useProfileRead(undefined, client, ['revision'], read);
    return <p>{data ?? 'Checking access'}</p>;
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

it("'picker' rejects a cursor cycle and retries the same cursor with earlier pages intact", async () => {
  const client = {};
  const cache = createQueryClient();
  const cursor = 'next';
  const request = vi
    .fn()
    .mockResolvedValueOnce({ items: [{ id: 'first' }], next: cursor })
    .mockResolvedValueOnce({ items: [{ id: 'discarded' }], next: cursor })
    .mockResolvedValueOnce({ items: [{ id: 'first' }, { id: 'last' }] });
  function View() {
    const result = useProfilePages(undefined, client, ['fixture'], request);
    return (
      <>
        <p>{result.items.map(({ id }) => id).join(' ')}</p>
        {result.error ? <p role="alert">Continuation failed</p> : null}
        <button onClick={result.more} disabled={!result.next}>
          More
        </button>
        <button onClick={result.retry}>Reload</button>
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
});
