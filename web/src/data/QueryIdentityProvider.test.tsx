import { useQueryClient } from '@tanstack/react-query';
import { act, render, screen } from '@testing-library/react';
import { StrictMode, useEffect } from 'react';
import { expect, it, vi } from 'vitest';
import { QueryIdentityProvider } from './QueryIdentityProvider';
import { useAuthorizedQuery } from './useAuthorizedQuery';
import { useQuerySession } from './queryIdentity';

it('conceals each retiring generation during delayed cleanup and ignores late replies', async () => {
  let resolveCleanup: (() => void) | undefined;
  let resolveOldRead: ((value: { value: string }) => void) | undefined;
  let oldSignal: AbortSignal | undefined;
  let response = 'original A';
  let holdRead = false;
  const readA = vi.fn((signal: AbortSignal) => {
    if (!holdRead) return Promise.resolve({ value: response });
    oldSignal = signal;
    return new Promise<{ value: string }>((resolve) => {
      resolveOldRead = resolve;
    });
  });
  const readB = vi.fn(async () => ({ value: 'intermediate B' }));
  const readC = vi.fn(async () => ({ value: 'latest C' }));

  function Reader({
    userId,
    read,
  }: {
    userId: string;
    read: (signal: AbortSignal) => Promise<{ value: string }>;
  }) {
    const { epoch } = useQuerySession();
    const client = useQueryClient();
    useEffect(() => {
      const cancel = client.cancelQueries.bind(client);
      const spy = vi.spyOn(client, 'cancelQueries').mockImplementationOnce(
        () =>
          new Promise<void>((resolve) => {
            resolveCleanup = resolve;
          }),
      );
      spy.mockImplementation(cancel);
      return () => spy.mockRestore();
    }, [client]);

    const result = useAuthorizedQuery({
      identity: { userId, authEpoch: epoch },
      key: ['probe'],
      read,
    });
    return (
      <>
        <output>{result.state.status === 'ready' ? result.state.value : 'Loading'}</output>
        <button onClick={() => window.dispatchEvent(new Event('focus'))}>Refresh</button>
      </>
    );
  }

  function view(
    epoch: number,
    userId: string,
    read: (signal: AbortSignal) => Promise<{ value: string }>,
  ) {
    return (
      <StrictMode>
        <QueryIdentityProvider epoch={epoch}>
          <Reader userId={userId} read={read} />
        </QueryIdentityProvider>
      </StrictMode>
    );
  }

  const page = render(view(0, 'fixture-a', readA));
  await screen.findByText('original A');
  holdRead = true;
  await act(async () => screen.getByRole('button', { name: 'Refresh' }).click());
  expect(oldSignal).toBeDefined();

  page.rerender(view(1, 'fixture-b', readB));
  expect(screen.queryByText('original A')).not.toBeInTheDocument();
  expect(readB).not.toHaveBeenCalled();
  expect(oldSignal?.aborted).toBe(true);

  page.rerender(view(2, 'fixture-c', readC));
  await screen.findByText('latest C');
  await act(async () => {
    resolveCleanup?.();
    resolveOldRead?.({ value: 'retired A' });
  });
  expect(screen.queryByText('retired A')).not.toBeInTheDocument();
  expect(screen.getByText('latest C')).toBeInTheDocument();

  response = 'latest A';
  holdRead = false;
  page.rerender(view(3, 'fixture-a', readA));
  await screen.findByText('latest A');
});
