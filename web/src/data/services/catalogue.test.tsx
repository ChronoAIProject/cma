import { act, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { ServiceSession } from '../../services/client';
import { renderHookWithQueryClient } from '../../test/query';
import { useChannelCatalogue } from './channels/catalogue';

const session: ServiceSession = {
  authenticated: true,
  subject: 'account-a',
  permissions: [],
  expires_at: 2_000_000_000,
};
const first = { items: [{ record_id: 'first' }], next_cursor: null };
const empty = { items: [], next_cursor: null };

afterEach(() => vi.unstubAllGlobals());

it('keeps a confirmed catalogue through refresh and transient failure, then withdraws it on denial', async () => {
  let respond!: (response: Response) => void;
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          respond = resolve;
        }),
    )
    .mockResolvedValueOnce(Response.json({ detail: 'Fixture unavailable' }, { status: 503 }))
    .mockResolvedValueOnce(Response.json(empty))
    .mockResolvedValueOnce(Response.json({ detail: 'Fixture denied' }, { status: 403 }));
  vi.stubGlobal('fetch', fetch);
  const denied = vi.fn();
  const hook = renderHookWithQueryClient(() => useChannelCatalogue(session, denied));

  expect(hook.result.current).toMatchObject({ value: undefined, busy: true });
  await act(async () => respond(Response.json(first)));
  await waitFor(() => expect(hook.result.current.value).toEqual(first));
  act(() => hook.result.current.refresh());
  expect(hook.result.current).toMatchObject({ value: first, busy: true });
  await waitFor(() => expect(hook.result.current.error).toBe('Fixture unavailable'));
  expect(hook.result.current.value).toEqual(first);
  act(() => hook.result.current.refresh());
  await waitFor(() => expect(hook.result.current.value).toEqual(empty));
  act(() => hook.result.current.refresh());
  await waitFor(() => expect(hook.result.current.withdrawn).toBe(true));
  expect(hook.result.current.value).toBeUndefined();
  expect(hook.result.current.refused).toBe(true);
  expect(denied).toHaveBeenCalledExactlyOnceWith(403);
  expect(fetch).toHaveBeenCalledTimes(4);
});

it('clears account-scoped rows and aborts a deferred reply after unmount', async () => {
  let respond!: (response: Response) => void;
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json(first))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          respond = resolve;
        }),
    );
  vi.stubGlobal('fetch', fetch);
  const denied = vi.fn();
  const hook = renderHookWithQueryClient(
    ({ subject }) => useChannelCatalogue({ ...session, subject }, denied),
    { initialProps: { subject: session.subject } },
  );

  await waitFor(() => expect(hook.result.current.value).toEqual(first));
  hook.rerender({ subject: 'account-b' });
  expect(hook.result.current.value).toBeUndefined();
  const signal = fetch.mock.calls[1]?.[1]?.signal;
  expect(signal?.aborted).toBe(false);
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(Response.json(first)));
  expect(hook.result.current.value).toBeUndefined();
  expect(denied).not.toHaveBeenCalled();
});
