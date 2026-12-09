import { ApiError } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { bot, botClient } from '../../bots/fixtures.test-support';
import type { BotClient } from '../../bots/model';
import { renderHookWithQueryClient as renderHook } from '../../test/query';
import { useGatewayConsumers } from './topology';

type List = BotClient['bots']['list'];
const empty = { items: [], next_after: null };

it('retains the previous list while refreshing, retries a transient failure, then clears on refusal', async () => {
  let settle!: (value: Awaited<ReturnType<List>>) => void;
  const list = vi
    .fn<List>()
    .mockResolvedValueOnce({ items: [bot], next_after: null })
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          settle = resolve;
        }),
    )
    .mockRejectedValueOnce(new ApiError(503, 'Temporary outage'))
    .mockResolvedValueOnce({ items: [bot], next_after: null })
    .mockRejectedValueOnce(new ApiError(403, 'Consumers refused'));
  const client = botClient({ list });
  const { result } = renderHook(() => useGatewayConsumers(client, 'viewer'));
  expect(result.current).toMatchObject({ busy: true, items: [] });
  await waitFor(() => expect(result.current.items).toEqual([bot]));
  act(() => result.current.refresh());
  await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
  expect(result.current.items).toEqual([bot]);

  await act(async () => {
    settle({ items: [bot], next_after: null });
  });
  await waitFor(() => expect(result.current.busy).toBe(false));
  act(() => result.current.refresh());
  await waitFor(() => expect(result.current.error).toBe('Temporary outage'));
  expect(result.current.items).toEqual([bot]);
  act(() => result.current.refresh());
  await waitFor(() => expect(result.current.error).toBeUndefined());
  expect(result.current.items).toEqual([bot]);
  act(() => result.current.refresh());
  await waitFor(() => expect(result.current.error).toBe('Consumers refused'));
  expect(result.current.items).toEqual([]);
  expect(list).toHaveBeenCalledTimes(5);
});

it('cancels a continuation when the viewer changes and drops its late rows', async () => {
  let finish!: (value: Awaited<ReturnType<List>>) => void;
  const list = vi
    .fn<List>()
    .mockResolvedValueOnce({ items: [bot], next_after: 'more' })
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce(empty);
  const client = botClient({ list });
  const hook = renderHook(({ viewer }) => useGatewayConsumers(client, viewer), {
    initialProps: { viewer: 'former' },
  });
  await waitFor(() => expect(hook.result.current.next).toBe('more'));
  act(() => hook.result.current.loadMore());
  await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
  expect(list.mock.calls[1]?.[0]).toMatchObject({ after: 'more', limit: 50 });
  hook.rerender({ viewer: 'current' });
  expect(hook.result.current.items).toEqual([]);
  expect(list.mock.calls[1]?.[0]?.signal?.aborted).toBe(true);
  await act(async () => finish({ items: [bot], next_after: null }));
  await waitFor(() => expect(hook.result.current.busy).toBe(false));
  expect(hook.result.current.items).toEqual([]);
  expect(list.mock.calls.map(([options]) => options?.after)).toEqual([
    undefined,
    'more',
    undefined,
  ]);
});
