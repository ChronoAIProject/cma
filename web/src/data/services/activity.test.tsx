import { act, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { HistoryPage } from '../../api-client/cmaeg/types/activity-history';
import { renderHookWithQueryClient } from '../../test/query';
import { useActivityHistory } from './activity';

const range = { from: '2026-10-27T00:00:00Z', until: '2026-10-28T00:00:00Z' };
const page: HistoryPage = {
  range,
  coverage: {
    complete_event_enumeration: true,
    gaps: [],
    retained_from: range.from,
    current_summaries: true,
  },
  items: [
    {
      history_event_id: 'fixture-history',
      activity: {
        event_id: 'fixture-event',
        source: { type: 'custom' },
        actor: { kind: 'human', id: 'fixture-actor', display_name: 'Fixture user' },
        conversation: { kind: 'private', id: 'fixture-conversation' },
        occurred_at: range.from,
        received_at: range.from,
        consumers: [],
      },
      detail_incomplete: false,
      detail_truncated: false,
      legacy_partial: false,
    },
  ],
  has_more: false,
};
const empty = { ...page, items: [], has_more: false, next_cursor: null };

afterEach(() => vi.unstubAllGlobals());

it('retries a transient initial read and withdraws previously loaded pages on denial', async () => {
  const first = { ...page, has_more: true, next_cursor: 'next-fixture-page' };
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json({}, { status: 503 }))
    .mockResolvedValueOnce(Response.json(first))
    .mockResolvedValueOnce(Response.json({}, { status: 403 }));
  vi.stubGlobal('fetch', fetch);
  const hook = renderHookWithQueryClient(() => useActivityHistory('channel', 'account-a', range));
  expect(hook.result.current).toMatchObject({ items: undefined, busy: true });
  await waitFor(() => expect(hook.result.current.error).toContain('Try again'));
  act(() => hook.result.current.next());
  await waitFor(() => expect(hook.result.current.items).toEqual(first.items));
  act(() => hook.result.current.next());
  await waitFor(() => expect(hook.result.current.denied).toBe(true));
  expect(hook.result.current.items).toBeUndefined();
  act(() => hook.result.current.next());
  expect(fetch).toHaveBeenCalledTimes(3);
});

it('clears sealed history on account change and cancels late replies after unmount', async () => {
  let respond!: (response: Response) => void;
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json(empty))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          respond = resolve;
        }),
    );
  vi.stubGlobal('fetch', fetch);
  const hook = renderHookWithQueryClient(
    ({ owner }) => useActivityHistory('channel', owner, range),
    { initialProps: { owner: 'account-a' } },
  );

  await waitFor(() => expect(hook.result.current.items).toEqual([]));
  hook.rerender({ owner: 'account-b' });
  expect(hook.result.current.items).toBeUndefined();
  const signal = fetch.mock.calls[1]?.[1]?.signal;
  expect(signal?.aborted).toBe(false);
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(Response.json(page)));
  expect(hook.result.current.items).toBeUndefined();
});
