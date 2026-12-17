import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Launch } from '@cma/client';
import { PUBLIC_RECORD, publicClient } from '../test/public';
import { useRecordedProgress } from './useRecordedProgress';

const pending: Launch = {
  ...PUBLIC_RECORD,
  state: 'message_pending',
  resolution: { ...PUBLIC_RECORD.resolution, agent: { state: 'reused', id: 'agt_example' } },
};
const ready: Launch = { ...pending, state: 'ready', event_head: 3, revision: 3 };

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(AbortSignal, 'timeout').mockImplementation((ms) => {
    const controller = new AbortController();
    setTimeout(() => controller.abort(), ms);
    return controller.signal;
  });
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function idleClient() {
  const client = publicClient();
  vi.mocked(client.requests.read).mockResolvedValue(pending);
  vi.mocked(client.requests.stream).mockImplementation(
    (_id, { signal }) =>
      new Promise((_resolve, reject) => {
        signal?.addEventListener('abort', () => reject(new Error('stream ended')), { once: true });
      }),
  );
  return client;
}

const advance = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms));

it('checks an idle stream only at rotation and reconnects from the confirmed snapshot', async () => {
  const client = idleClient();
  const next = { ...pending, event_head: 2, revision: 2 };
  vi.mocked(client.requests.read)
    .mockResolvedValueOnce(pending)
    .mockResolvedValueOnce(next)
    .mockResolvedValue(ready);
  const { result, unmount } = renderHook(() => useRecordedProgress(client, pending.id));
  await advance(44_999);
  expect(client.requests.read).toHaveBeenCalledTimes(1);
  await advance(1);
  expect(result.current.error).toBeUndefined();
  expect(result.current.record).toBe(next);
  expect(vi.mocked(client.requests.stream).mock.calls[1]?.[1].after).toBe(next.event_head);
  await advance(90_000);
  expect(result.current.record).toBe(ready);
  expect(client.requests.read).toHaveBeenCalledTimes(3);
  expect(client.requests.stream).toHaveBeenCalledTimes(2);
  expect(client.requests.start).not.toHaveBeenCalled();
  expect(client.requests.createOrResumeBound).not.toHaveBeenCalled();
  unmount();
});

it('preserves a recorded failure at rotation without reporting a stream outage', async () => {
  const client = idleClient();
  const failed: Launch = {
    ...ready,
    state: 'failed_terminal',
    first_message: 'failed',
    failure: {
      code: 'first_message_failed',
      retryable: false,
      safe_detail: '',
      occurred_at: pending.updated_at,
    },
  };
  vi.mocked(client.requests.read).mockResolvedValueOnce(pending).mockResolvedValue(failed);
  const { result, unmount } = renderHook(() => useRecordedProgress(client, pending.id));
  await advance(90_000);
  expect(result.current.record).toBe(failed);
  expect(result.current.error).toBeUndefined();
  expect(client.requests.stream).toHaveBeenCalledTimes(1);
  expect(client.requests.read).toHaveBeenCalledTimes(2);
  unmount();
});

it('reports a failed snapshot at rotation and recovers through polling', async () => {
  const client = idleClient();
  vi.mocked(client.requests.read)
    .mockResolvedValueOnce(pending)
    .mockRejectedValueOnce(new Error('offline'))
    .mockResolvedValue(ready);
  const { result, unmount } = renderHook(() => useRecordedProgress(client, pending.id));
  await advance(45_000);
  expect(result.current.record).toBe(pending);
  expect(result.current.error).toBeDefined();
  expect(client.requests.stream).toHaveBeenCalledTimes(1);
  await advance(3000);
  expect(result.current.record).toBe(ready);
  expect(result.current.error).toBeUndefined();
  expect(client.requests.read).toHaveBeenCalledTimes(3);
  unmount();
});

it.each([true, false])(
  'holds the delivered event floor until the next read catches up (%s)',
  async (caughtUp) => {
    const client = publicClient();
    vi.mocked(client.requests.read)
      .mockResolvedValueOnce(pending)
      .mockResolvedValueOnce(pending)
      .mockResolvedValueOnce(caughtUp ? ready : { ...ready, event_head: 2 })
      .mockResolvedValue(ready);
    vi.mocked(client.requests.stream).mockImplementation(async (id, { onEvent }) => {
      await onEvent({
        launch_id: id,
        seq: ready.event_head,
        appended_at: ready.updated_at,
        kind: { type: 'state_changed', from: pending.state, to: ready.state },
      });
    });
    const { result, unmount } = renderHook(() => useRecordedProgress(client, pending.id));
    await advance(2999);
    expect(result.current.record).toBe(pending);
    expect(result.current.error).toBeUndefined();
    expect(client.requests.read).toHaveBeenCalledTimes(2);
    expect(client.requests.stream).toHaveBeenCalledTimes(1);
    await advance(1);
    if (!caughtUp) {
      expect(result.current.record).toBe(pending);
      expect(result.current.error).toBeDefined();
      await advance(6000);
    }
    expect(result.current.record).toBe(ready);
    expect(result.current.error).toBeUndefined();
    unmount();
  },
);
