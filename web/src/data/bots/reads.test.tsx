import { ApiError } from '@cma/client';
import { focusManager, QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { bot, botClient, BotReads } from '../../bots/fixtures.test-support';
import type { BotClient } from '../../bots/model';
import { renderHookWithQueryClient } from '../../test/query';
import { createQueryClient } from '../queryClient';
import { QueryIdentity, type QueryAuthority } from '../queryIdentity';
import { useRead } from '../read/useRead';
import { botConnections, botDetail, botList } from './reads';

/** What a consumer page shows, whichever state its read is in. */
function shown<T>(reading: ReturnType<typeof useRead<string, T>>) {
  return {
    value: reading.state === 'ready' ? reading.value : undefined,
    fresh: reading.state === 'ready' && reading.fresh,
    denial: reading.state === 'refused' ? reading.error : undefined,
    error: 'problem' in reading ? reading.problem?.error.message : undefined,
    reload: () => void reading.refresh(),
  };
}

it.each([429, 503])('holds a scoped %i retry floor after the retry budget ends', async (status) => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const cache = createQueryClient();
  const started = Date.now();
  const attempts: number[] = [];
  const get = vi.fn(async () => {
    attempts.push(Date.now() - started);
    if (attempts.length <= 4)
      throw new ApiError(status, 'Fixture retry', undefined, undefined, 9_000);
    return bot;
  });
  const client = botClient({ get });
  let session = new AbortController();
  const useDetail = () => shown(useRead(botDetail, bot.bot_id));
  const wrapper = ({ children }: { children: ReactNode }) => {
    const signal = session.signal;
    const authority: QueryAuthority = {
      epoch: 0,
      ready: !signal.aborted,
      sessionSignal: signal,
      canRead: () => !signal.aborted,
    };
    return (
      <QueryClientProvider client={cache}>
        <QueryIdentity value={authority}>
          <BotReads client={client}>{children}</BotReads>
        </QueryIdentity>
      </QueryClientProvider>
    );
  };
  const view = renderHook(useDetail, { wrapper });
  const advance = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms));

  try {
    await advance(32_001);
    expect(attempts).toEqual([0, 9_000, 18_000, 27_000]);
    act(() => view.result.current.reload());
    act(() => session.abort());
    view.rerender();
    await advance(1);
    session = new AbortController();
    view.unmount();
    const resumed = renderHook(() => ({ first: useDetail(), second: useDetail() }), { wrapper });
    try {
      act(() => focusManager.setFocused(false));
      act(() => focusManager.setFocused(true));
      void cache.invalidateQueries();
      await advance(3_997);
      expect(attempts).toHaveLength(4);
      act(() => focusManager.setFocused(false));
      await advance(2);
      expect(attempts).toHaveLength(4);
      act(() => focusManager.setFocused(true));
      await advance(1);
      expect(attempts).toEqual([0, 9_000, 18_000, 27_000, 36_001]);
      expect(resumed.result.current.first.value).toEqual(bot);
      expect(resumed.result.current.second.value).toEqual(bot);
    } finally {
      resumed.unmount();
    }
  } finally {
    view.unmount();
    focusManager.setFocused(undefined);
    cache.clear();
    vi.restoreAllMocks();
    vi.useRealTimers();
  }
});

it('keeps a Bot page during refresh, replaces it with an empty page, and clears it on denial', async () => {
  type BotPage = Awaited<ReturnType<BotClient['bots']['list']>>;
  let respond!: (value: BotPage) => void;
  const pending = new Promise<BotPage>((resolve) => {
    respond = resolve;
  });
  const empty = { items: [], next_after: null };
  const denied = new ApiError(403, 'Fixture denied');
  const list = vi
    .fn<BotClient['bots']['list']>()
    .mockResolvedValueOnce({ items: [bot], next_after: 'next-page' })
    .mockImplementationOnce(() => pending)
    .mockRejectedValueOnce(denied);
  const client = botClient({ list });
  const hook = renderHookWithQueryClient(() => shown(useRead(botList, { after: 'first-page' })), {
    wrapper: ({ children }) => <BotReads client={client}>{children}</BotReads>,
  });

  expect(hook.result.current).toMatchObject({ value: undefined, fresh: false });
  await waitFor(() => expect(hook.result.current.value?.items).toEqual([bot]));
  expect(list.mock.calls[0]?.[0]).toMatchObject({ after: 'first-page', limit: 50 });
  act(() => hook.result.current.reload());
  await waitFor(() => expect(hook.result.current.fresh).toBe(false));
  expect(hook.result.current.value?.items).toEqual([bot]);
  await act(async () => respond(empty));
  await waitFor(() => expect(hook.result.current.value).toEqual(empty));

  act(() => hook.result.current.reload());
  await waitFor(() => expect(hook.result.current.denial).toBe(denied));
  expect(hook.result.current.value).toBeUndefined();
  expect(list).toHaveBeenCalledTimes(3);
});

it('clears Bot connections across owners and aborts the new read on unmount', async () => {
  type Connections = Awaited<ReturnType<BotClient['bots']['connections']>>;
  const oldValue = [{ connection_ref: 'fixture-connection', label: 'Previous account' }];
  let respond!: (value: Connections) => void;
  const pending = new Promise<Connections>((resolve) => {
    respond = resolve;
  });
  const connections = vi
    .fn<BotClient['bots']['connections']>()
    .mockResolvedValueOnce(oldValue)
    .mockRejectedValueOnce(new ApiError(503, 'Fixture outage'))
    .mockImplementationOnce(() => pending);
  const client = botClient({ connections });
  let epoch = 0;
  const hook = renderHookWithQueryClient(() => shown(useRead(botConnections, null)), {
    wrapper: ({ children }) => (
      <QueryIdentity value={{ epoch, ready: true, canRead: () => true }}>
        <BotReads client={client}>{children}</BotReads>
      </QueryIdentity>
    ),
  });
  await waitFor(() => expect(hook.result.current.value).toEqual(oldValue));
  epoch = 1;
  hook.rerender();
  expect(hook.result.current.value).toBeUndefined();
  await waitFor(() => expect(hook.result.current.error).toBe('Fixture outage'));

  act(() => hook.result.current.reload());
  await waitFor(() => expect(connections).toHaveBeenCalledTimes(3));
  const signal = connections.mock.calls[2]?.[0]?.signal;
  const last = hook.result.current;
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(oldValue));
  expect(hook.result.current).toBe(last);
});
