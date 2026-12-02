import { act, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { configurationView, revisionChannel } from '../../../build/fixtures/channelProfileRevision';
import { renderHookWithQueryClient as renderHook } from '../../test/query';
import { useProfileRevisionRead } from './profileRevisions';

afterEach(() => vi.unstubAllGlobals());

it('reads configuration, suppresses stale advice on refresh, and recovers a transient refusal', async () => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json(configurationView()))
    .mockResolvedValueOnce(Response.json({ title: 'Try again' }, { status: 503 }))
    .mockResolvedValueOnce(Response.json(configurationView()));
  vi.stubGlobal('fetch', fetch);
  const hook = renderHook(
    ({ sequence }) => useProfileRevisionRead(revisionChannel, 'viewer', true, sequence),
    {
      initialProps: { sequence: 0 },
    },
  );
  expect(hook.result.current.data).toBeUndefined();
  await waitFor(() => expect(hook.result.current.data?.kind).toBe('observed'));
  hook.rerender({ sequence: 1 });
  expect(hook.result.current.data).toBeUndefined();
  await waitFor(() => expect(hook.result.current.error).toMatchObject({ status: 503 }));
  expect(fetch).toHaveBeenCalledTimes(2);
  hook.rerender({ sequence: 2 });
  await waitFor(() => expect(hook.result.current.data?.kind).toBe('observed'));
  expect(fetch).toHaveBeenCalledTimes(3);
});

it('cancels advice when the viewer changes and refuses the current account without a legacy lookup', async () => {
  let respond!: (value: Response) => void;
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          respond = resolve;
        }),
    )
    .mockResolvedValueOnce(Response.json({}, { status: 403 }));
  vi.stubGlobal('fetch', fetch);
  const hook = renderHook(
    ({ subject }) => useProfileRevisionRead(revisionChannel, subject, false, 0),
    {
      initialProps: { subject: 'former' },
    },
  );
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
  hook.rerender({ subject: 'current' });
  expect(fetch.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => respond(Response.json(configurationView())));
  await waitFor(() => expect(hook.result.current.error).toMatchObject({ status: 403 }));
  expect(hook.result.current.data).toBeUndefined();
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(fetch.mock.calls.every(([path]) => String(path).endsWith('/configuration-view'))).toBe(
    true,
  );
});
