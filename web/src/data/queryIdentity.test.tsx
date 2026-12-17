import { act, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { createQueryClient } from './queryClient';
import { QueryIdentity, runQueryRead, useQueryIdentity } from './queryIdentity';
import { useBot } from './bots';
import { bot, botClient } from '../bots/fixtures.test-support';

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

it('fences an accepted Bot command that was awaiting cancellation under the previous authority', async () => {
  const cache = createQueryClient();
  const session = new AbortController();
  const accepted = pending();
  const get = vi.fn(async () => bot);
  const client = botClient({ get });
  let epoch = 0;
  function Wrapper({ children }: { children: ReactNode }) {
    const authority = useQueryIdentity(cache, epoch, session.signal, true);
    return (
      <QueryClientProvider client={cache}>
        <QueryIdentity value={authority}>{children}</QueryIdentity>
      </QueryClientProvider>
    );
  }
  const view = renderHook(() => useBot('owner', client, bot.bot_id), { wrapper: Wrapper });
  await waitFor(() => expect(view.result.current.value).toEqual(bot));
  const hold = vi.spyOn(cache, 'cancelQueries').mockReturnValueOnce(accepted.promise);
  const old = view.result.current.acceptCommand({ ...bot, name: 'Retired result' }, session.signal);
  epoch = 1;
  view.rerender();
  await waitFor(() => expect(view.result.current.value).toEqual(bot));
  await act(async () => {
    accepted.finish();
    await old;
  });
  expect(view.result.current.value?.name).toBe(bot.name);
  expect(
    cache
      .getQueryCache()
      .getAll()
      .every((query) => query.queryKey[2] === 1),
  ).toBe(true);
  expect(hold).toHaveBeenCalledTimes(2);
});
