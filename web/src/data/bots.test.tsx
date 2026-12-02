import { ApiError } from '@cma/client';
import { focusManager, QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { bot, botClient } from '../bots/fixtures.test-support';
import { useBot } from './bots';
import { createQueryClient } from './queryClient';
import { QueryIdentity, type QueryAuthority } from './queryIdentity';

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
  const useRead = () => useBot('owner', client, bot.bot_id);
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
        <QueryIdentity value={authority}>{children}</QueryIdentity>
      </QueryClientProvider>
    );
  };
  const view = renderHook(useRead, { wrapper });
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
    const resumed = renderHook(() => ({ first: useRead(), second: useRead() }), { wrapper });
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
