import { act, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { createQueryClient } from './queryClient';
import { QueryIdentity, runQueryRead, useQueryIdentity } from './queryIdentity';
import { botDetail } from './bots/reads';
import { useRead } from './read/useRead';
import { useReadCache } from './read/useReadCache';
import { bot, botClient, BotReads } from '../bots/fixtures.test-support';

function pending() {
  let finish!: () => void;
  const promise = new Promise<void>((resolve) => {
    finish = resolve;
  });
  return { promise, finish };
}

it('waits for the newest identity cleanup when an account returns before cancellation finishes', async () => {
  const cache = createQueryClient();
  const first = new AbortController();
  const second = new AbortController();
  const returned = new AbortController();
  const early = pending();
  const latest = pending();
  vi.spyOn(cache, 'cancelQueries')
    .mockReturnValueOnce(early.promise)
    .mockReturnValueOnce(latest.promise);
  const boundary = renderHook(
    ({ epoch, session }) => useQueryIdentity(cache, epoch, session.signal, true),
    { initialProps: { epoch: 0, session: first } },
  );
  const oldAuthority = boundary.result.current;
  expect(oldAuthority.canRead()).toBe(true);
  boundary.rerender({ epoch: 1, session: second });
  boundary.rerender({ epoch: 2, session: returned });
  expect(oldAuthority.canRead()).toBe(false);
  expect(boundary.result.current.ready).toBe(false);
  await act(async () => latest.finish());
  expect(boundary.result.current.canRead()).toBe(true);

  cache.setQueryData(['owner', 'bots', 2], 'current record');
  await act(async () => early.finish());
  expect(cache.getQueryData(['owner', 'bots', 2])).toBe('current record');
});

it('aborts an in-flight read and withholds it while auth retains the account during an outage', async () => {
  const cache = createQueryClient();
  const session = new AbortController();
  const recovery = new AbortController();
  const boundary = renderHook(
    ({ signal, verified }) => useQueryIdentity(cache, 0, signal, verified),
    { initialProps: { signal: session.signal, verified: true } },
  );
  const request = pending();
  const read = vi.fn(async () => {
    await request.promise;
    return 'owner record';
  });
  const authority = boundary.result.current;
  const work = runQueryRead(authority, new AbortController().signal, read);
  const rejected = expect(work).rejects.toMatchObject({ name: 'AbortError' });
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  act(() => session.abort());
  boundary.rerender({ signal: session.signal, verified: false });
  expect(authority.canRead()).toBe(false);
  expect(boundary.result.current.ready).toBe(false);
  expect(read.mock.calls).toHaveLength(1);
  request.finish();
  await rejected;
  const noRead = vi.fn();
  await expect(
    runQueryRead(boundary.result.current, recovery.signal, noRead),
  ).rejects.toMatchObject({
    name: 'AbortError',
  });
  expect(noRead).not.toHaveBeenCalled();
  boundary.rerender({ signal: recovery.signal, verified: true });
  expect(boundary.result.current.canRead()).toBe(true);
});

it('keeps a command accepted by the previous account out of the next one', async () => {
  const cache = createQueryClient();
  const session = new AbortController();
  const client = botClient({ get: vi.fn(async () => bot) });
  let epoch = 0;
  function Wrapper({ children }: { children: ReactNode }) {
    const authority = useQueryIdentity(cache, epoch, session.signal, true);
    return (
      <QueryClientProvider client={cache}>
        <QueryIdentity value={authority}>
          <BotReads client={client}>{children}</BotReads>
        </QueryIdentity>
      </QueryClientProvider>
    );
  }
  const view = renderHook(
    () => ({ consumer: useRead(botDetail, bot.bot_id), reads: useReadCache() }),
    { wrapper: Wrapper },
  );
  const current = { state: 'ready', value: bot };
  await waitFor(() => expect(view.result.current.consumer).toMatchObject(current));
  const { accept } = view.result.current.reads;
  const retired = { ...bot, name: 'Retired result' };
  act(() => accept(botDetail, bot.bot_id, retired));
  epoch = 1;
  view.rerender();
  expect(view.result.current.consumer.state).toBe('loading');
  await waitFor(() => expect(view.result.current.consumer).toMatchObject(current));
  act(() => accept(botDetail, bot.bot_id, retired));
  expect(view.result.current.consumer).toMatchObject(current);
  expect(
    cache
      .getQueryCache()
      .getAll()
      .every((query) => query.queryKey[2] === 1),
  ).toBe(true);
});
