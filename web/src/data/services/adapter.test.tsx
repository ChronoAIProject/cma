import { act, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { renderHookWithQueryClient } from '../../test/query';
import { useServiceSession } from './adapter';

const session = {
  authenticated: true,
  subject: 'account-a',
  permissions: [],
  expires_at: 2_000_000_000,
};
afterEach(() => vi.unstubAllGlobals());

it('withholds a session during verification and replaces it after a refused refresh', async () => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json(session))
    .mockResolvedValueOnce(Response.json({}, { status: 403 }))
    .mockResolvedValueOnce(Response.json({}, { status: 503 }))
    .mockResolvedValueOnce(Response.json(session));
  vi.stubGlobal('fetch', fetch);
  const hook = renderHookWithQueryClient(() =>
    useServiceSession('event-gateway', 'account-a', 'scope', 0, false),
  );
  expect(hook.result.current.data).toBeUndefined();
  await waitFor(() => expect(hook.result.current.data).toEqual(session));
  const refresh = () => act(() => window.dispatchEvent(new Event('focus')));
  refresh();
  await waitFor(() => expect(hook.result.current.error).toMatchObject({ status: 403 }));
  expect(hook.result.current.data).toBeUndefined();
  refresh();
  await waitFor(() => expect(hook.result.current.error).toMatchObject({ status: 503 }));
  refresh();
  await waitFor(() => expect(hook.result.current.data).toEqual(session));
});

it('does not retain verified service data across viewers or publish a late reply after unmount', async () => {
  let respond!: (response: Response) => void;
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json(session))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          respond = resolve;
        }),
    );
  vi.stubGlobal('fetch', fetch);
  const hook = renderHookWithQueryClient(
    ({ viewer }) => useServiceSession('event-gateway', viewer, 'scope', 0, false),
    { initialProps: { viewer: 'account-a' } },
  );
  await waitFor(() => expect(hook.result.current.data).toEqual(session));
  hook.rerender({ viewer: 'account-b' });
  expect(hook.result.current.data).toBeUndefined();
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
  const signal = fetch.mock.calls[1]?.[1]?.signal;
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(Response.json(session)));
  expect(hook.result.current.data).toBeUndefined();
});
