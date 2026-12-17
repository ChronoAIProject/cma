import { act, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { renderHookWithQueryClient as renderHook } from '../../../test/query';
import { useChannelRecoveryCheck, useChannelSave } from './save';

afterEach(() => vi.unstubAllGlobals());

it('only replays a 503 Channel save on explicit retry', async () => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json({}, { status: 503 }))
    .mockResolvedValueOnce(Response.json({ channel_id: 'example' }));
  vi.stubGlobal('fetch', fetch);
  const { result } = renderHook(useChannelSave);
  const request = { path: '/v1/channels/example', method: 'PUT', body: '{}' } as const;
  await act(async () => {
    await expect(result.current.run(request, 'original')).rejects.toMatchObject({ status: 503 });
  });
  expect(fetch).toHaveBeenCalledTimes(1);
  await act(async () => {
    await expect(result.current.run(request, 'original')).resolves.toEqual({
      channel_id: 'example',
    });
  });
  expect(fetch).toHaveBeenCalledTimes(2);
  for (const [url, options] of fetch.mock.calls) {
    expect(url).toBe('/api/event-gateway/v1/channels/example');
    expect(options).toMatchObject({
      method: 'PUT',
      body: '{}',
      headers: { 'Idempotency-Key': 'original' },
    });
  }
});

it('cancels an unmounted recovery lookup and ignores its late address', async () => {
  let respond!: (value: Response) => void;
  const fetch = vi.fn<typeof globalThis.fetch>().mockImplementation(
    () =>
      new Promise((resolve) => {
        respond = resolve;
      }),
  );
  vi.stubGlobal('fetch', fetch);
  const hook = renderHook(useChannelRecoveryCheck);
  let pending!: Promise<unknown>;
  act(() => {
    pending = hook.result.current.run('record/example').catch((cause: unknown) => cause);
  });
  await waitFor(() => expect(fetch).toHaveBeenCalledOnce());
  hook.unmount();
  expect(fetch.mock.calls[0]?.[0]).toBe('/api/event-gateway/v1/channel-records/record%2Fexample');
  expect(fetch.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => respond(Response.json({ channel_id: 'late' })));
  await expect(pending).resolves.toMatchObject({ name: 'AbortError' });
});
