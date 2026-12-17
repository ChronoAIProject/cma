import { act, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { renderHookWithQueryClient as renderHook } from '../../test/query';
import { useChannelNodeTest } from './nodeTests';

afterEach(() => vi.unstubAllGlobals());

it('tracks only the selected target and leaves a pending action settled by its original response', async () => {
  let finish!: (value: Response) => void;
  const fetch = vi.fn<typeof globalThis.fetch>().mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  vi.stubGlobal('fetch', fetch);
  const hook = renderHook(({ target }) => useChannelNodeTest(target), {
    initialProps: { target: 'former' },
  });
  expect(hook.result.current.busy).toBe(false);
  let report!: ReturnType<typeof hook.result.current.run>;
  act(() => {
    report = hook.result.current.run('/v1/channels/former/test');
  });
  await waitFor(() => expect(hook.result.current.busy).toBe(true));
  expect(fetch).toHaveBeenCalledExactlyOnceWith(
    '/api/event-gateway/v1/channels/former/test',
    expect.objectContaining({ method: 'POST', signal: expect.any(AbortSignal) }),
  );
  hook.rerender({ target: 'current' });
  expect(hook.result.current.busy).toBe(false);
  await act(async () => finish(Response.json({ checks: [] })));
  await expect(report).resolves.toEqual({ checks: [] });
  expect(hook.result.current.busy).toBe(false);
});

it('never retries a refused or unavailable test automatically', async () => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json({}, { status: 403 }))
    .mockResolvedValueOnce(Response.json({}, { status: 503 }))
    .mockResolvedValueOnce(Response.json({ first_text: 'Example result' }));
  vi.stubGlobal('fetch', fetch);
  const { result } = renderHook(() => useChannelNodeTest('example'));
  await act(async () => {
    await expect(result.current.run('/v1/channels/example/test')).rejects.toMatchObject({
      status: 403,
    });
    expect(fetch).toHaveBeenCalledTimes(1);
    await expect(result.current.run('/v1/channels/example/test')).rejects.toMatchObject({
      status: 503,
    });
    expect(fetch).toHaveBeenCalledTimes(2);
    await expect(result.current.run('/v1/channels/example/test')).resolves.toEqual({
      first_text: 'Example result',
    });
  });
  expect(fetch).toHaveBeenCalledTimes(3);
});
