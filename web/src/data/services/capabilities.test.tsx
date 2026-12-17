import { act, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { ServiceSession } from '../../services/client';
import { renderHookWithQueryClient } from '../../test/query';
import { useGatewayCapabilities } from './capabilities';

const session: ServiceSession = {
  authenticated: true,
  subject: 'account-a',
  permissions: [],
  expires_at: 2_000_000_000,
};
const capabilities = {
  relay_authoring: { platforms: [] },
  source_features: ['fixture-feature'],
};
afterEach(() => vi.unstubAllGlobals());

it('distinguishes denial, outage, an empty legacy reply and a successful retry', async () => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json({}, { status: 403 }))
    .mockResolvedValueOnce(Response.json({}, { status: 503 }))
    .mockResolvedValueOnce(Response.json({}))
    .mockResolvedValueOnce(Response.json(capabilities));
  vi.stubGlobal('fetch', fetch);
  const denied = vi.fn();
  const hook = renderHookWithQueryClient(() => useGatewayCapabilities(session, denied));
  expect(hook.result.current.status).toBe('loading');
  await waitFor(() => expect(denied).toHaveBeenCalledExactlyOnceWith(403));
  expect(hook.result.current.status).toBe('failed');
  act(() => hook.result.current.retry?.());
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(hook.result.current.status).toBe('failed'));
  act(() => hook.result.current.retry?.());
  await waitFor(() => expect(hook.result.current.status).toBe('legacy'));
  act(() => hook.result.current.retry?.());
  await waitFor(() =>
    expect(hook.result.current).toMatchObject({
      status: 'ready',
      sourceFeatures: ['fixture-feature'],
    }),
  );
});

it('clears capabilities across accounts and suppresses late refusals after unmount', async () => {
  let respond!: (response: Response) => void;
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json(capabilities))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          respond = resolve;
        }),
    );
  vi.stubGlobal('fetch', fetch);
  const denied = vi.fn();
  const hook = renderHookWithQueryClient(
    ({ subject }) => useGatewayCapabilities({ ...session, subject }, denied),
    { initialProps: { subject: session.subject } },
  );
  await waitFor(() => expect(hook.result.current.status).toBe('ready'));
  hook.rerender({ subject: 'account-b' });
  expect(hook.result.current).toMatchObject({ status: 'loading' });
  expect(hook.result.current.sourceFeatures).toBeUndefined();
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
  const signal = fetch.mock.calls[1]?.[1]?.signal;
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(Response.json({}, { status: 403 })));
  expect(denied).not.toHaveBeenCalled();
});
