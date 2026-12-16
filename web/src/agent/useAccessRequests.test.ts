import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { TransportError } from '@cma/client';
import { accessRequests, AgentAccessError, type AgentAccessRequest } from './accessRequests';
import { useAccessRequests } from './useAccessRequests';

const request: AgentAccessRequest = {
  id: 'request-one',
  agent_id: 'agt_one',
  status: 'applying',
  services: ['storage'],
  reason: 'Save work',
};
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each(['pending', 'connecting', 'applying'] as const)(
  'polls unchanged %s access requests every two seconds until the server settles them',
  async (status) => {
    vi.useFakeTimers();
    const pending = { ...request, status };
    const list = vi.spyOn(accessRequests, 'list').mockResolvedValue([pending]);
    const { result } = renderHook(() => useAccessRequests('agt_one', 'owner', true, false, 0));
    const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

    await act(async () => {});
    expect(list).toHaveBeenCalledOnce();
    expect(result.current.requests).toEqual([pending]);
    for (let count = 1; count <= 3; count++) {
      await advance(1_999);
      expect(list).toHaveBeenCalledTimes(count);
      await advance(1);
      expect(list).toHaveBeenCalledTimes(count + 1);
    }

    const settled = { ...pending, status: 'succeeded' as const };
    list.mockResolvedValue([settled]);
    await advance(1_999);
    expect(list).toHaveBeenCalledTimes(4);
    await advance(1);
    expect(list).toHaveBeenCalledTimes(5);
    expect(result.current.requests).toEqual([settled]);

    await advance(59_999);
    expect(list).toHaveBeenCalledTimes(5);
    await advance(1);
    expect(list).toHaveBeenCalledTimes(6);
  },
);

it('publishes recovered and subsequent pending access requests for the same owner', async () => {
  vi.useFakeTimers();
  const recovered = { ...request, reason: 'Recovered request' };
  const following = { ...recovered, reason: 'Next observation' };
  const list = vi
    .spyOn(accessRequests, 'list')
    .mockResolvedValueOnce([request])
    .mockRejectedValueOnce(new AgentAccessError(503, 'First transient failure', 3_000))
    .mockRejectedValueOnce(new AgentAccessError(503, 'Second transient failure', 4_000))
    .mockResolvedValueOnce([recovered])
    .mockResolvedValueOnce([following]);
  const { result } = renderHook(() => useAccessRequests('agt_one', 'owner', true, false, 0));
  const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

  await act(async () => {});
  expect(result.current.requests).toEqual([request]);
  await advance(2_000);
  expect(result.current).toMatchObject({ requests: [request], error: 'unavailable' });
  await advance(2_999);
  expect(list).toHaveBeenCalledTimes(2);
  await advance(1);
  expect(result.current).toMatchObject({ requests: [request], error: 'unavailable' });
  await advance(3_999);
  expect(list).toHaveBeenCalledTimes(3);
  await advance(1);
  expect(list).toHaveBeenCalledTimes(4);
  expect(result.current.requests).toEqual([recovered]);
  expect(result.current.error).toBeUndefined();

  await advance(1_999);
  expect(list).toHaveBeenCalledTimes(4);
  await advance(1);
  expect(list).toHaveBeenCalledTimes(5);
  expect(result.current.requests).toEqual([following]);
  expect(result.current.error).toBeUndefined();
});

it('refreshes on turn start and keeps conversation updates within the polling cadence', async () => {
  vi.useFakeTimers();
  const list = vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  const { rerender } = renderHook(
    ({ running, cursor }) => useAccessRequests('agt_one', 'owner', true, running, cursor),
    {
      initialProps: { running: false, cursor: 0 },
    },
  );
  await act(async () => {});
  expect(list).toHaveBeenCalledOnce();
  rerender({ running: true, cursor: 0 });
  await act(() => vi.advanceTimersByTimeAsync(100));
  expect(list).toHaveBeenCalledTimes(2);
  await act(() => vi.advanceTimersByTimeAsync(6_900));
  expect(list).toHaveBeenCalledTimes(4);
  rerender({ running: true, cursor: 1 });
  await act(() => vi.advanceTimersByTimeAsync(14_999));
  expect(list).toHaveBeenCalledTimes(4);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(list).toHaveBeenCalledTimes(5);
  rerender({ running: false, cursor: 2 });
  await act(() => vi.advanceTimersByTimeAsync(59_999));
  expect(list).toHaveBeenCalledTimes(5);
  list.mockResolvedValue([request]);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(list).toHaveBeenCalledTimes(6);
  await act(() => vi.advanceTimersByTimeAsync(1_999));
  expect(list).toHaveBeenCalledTimes(6);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(list).toHaveBeenCalledTimes(7);
});

it('retains requests on read failure but clears them across owners and ignores stale replies', async () => {
  vi.useFakeTimers();
  const list = vi.spyOn(accessRequests, 'list').mockResolvedValue([request]);
  const { result, rerender } = renderHook(
    ({ owner }) => useAccessRequests('agt_one', owner, true, false, ''),
    { initialProps: { owner: 'one' } },
  );
  await act(async () => {});
  expect(result.current.requests).toEqual([request]);
  list.mockRejectedValueOnce(new TransportError('unavailable'));
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(result.current.requests).toEqual([request]);
  expect(result.current.error).toBe('unavailable');
  let finish!: (value: readonly AgentAccessRequest[]) => void;
  list.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  await act(() => vi.advanceTimersByTimeAsync(5000));
  list.mockResolvedValue([]);
  rerender({ owner: 'two' });
  expect(result.current.requests).toEqual([]);
  await act(async () => {
    finish([request]);
  });
  expect(result.current.requests).toEqual([]);
  expect(result.current.error).toBeUndefined();
});

it('refreshes after a local decision and stops when disabled', async () => {
  vi.useFakeTimers();
  const list = vi.spyOn(accessRequests, 'list').mockResolvedValue([request]);
  const { result, rerender } = renderHook(
    ({ enabled }) => useAccessRequests('agt_one', 'owner', enabled, false, ''),
    { initialProps: { enabled: true } },
  );
  await act(async () => {});
  const terminal = { ...request, status: 'succeeded' as const };
  act(() => result.current.update(terminal));
  expect(result.current.requests).toEqual([terminal]);
  list.mockResolvedValue([terminal]);
  act(() => result.current.refresh());
  await act(() => vi.advanceTimersByTimeAsync(100));
  expect(list).toHaveBeenCalledTimes(2);
  rerender({ enabled: false });
  await act(() => vi.advanceTimersByTimeAsync(60000));
  expect(list).toHaveBeenCalledTimes(2);
  expect(result.current.requests).toEqual([]);
});

it('withdraws requests on permanent refusal and aborts a retry when unmounted', async () => {
  vi.useFakeTimers();
  let respond!: (value: readonly AgentAccessRequest[]) => void;
  const pending = new Promise<readonly AgentAccessRequest[]>((resolve) => {
    respond = resolve;
  });
  const list = vi
    .spyOn(accessRequests, 'list')
    .mockResolvedValueOnce([request])
    .mockRejectedValueOnce(new AgentAccessError(403, 'Fixture forbidden'))
    .mockReturnValueOnce(pending);
  const hook = renderHook(() => useAccessRequests('agt_one', 'owner', true, false, 0));
  expect(hook.result.current.requests).toEqual([]);
  await act(async () => {});
  expect(hook.result.current.requests).toEqual([request]);

  act(() => hook.result.current.refresh());
  await act(() => vi.advanceTimersByTimeAsync(100));
  expect(hook.result.current).toMatchObject({
    requests: [],
    error: 'unavailable',
  });
  act(() => hook.result.current.refresh());
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(list).toHaveBeenCalledTimes(3);
  const signal = list.mock.calls[2]?.[1];
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond([request]));
  expect(hook.result.current.requests).toEqual([]);
});

it('keeps the server retry floor across turn changes and live events', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const list = vi
    .spyOn(accessRequests, 'list')
    .mockResolvedValue([{ ...request, status: 'pending' }]);
  list.mockRejectedValueOnce(new AgentAccessError(429, 'Limited', 10_000, 'rate_limited'));
  const { rerender } = renderHook(
    ({ running, revision }) =>
      useAccessRequests(request.agent_id, 'owner', true, running, revision),
    { initialProps: { running: false, revision: 0 } },
  );
  await act(() => vi.advanceTimersByTimeAsync(0));
  rerender({ running: true, revision: 1 });
  rerender({ running: false, revision: 2 });
  rerender({ running: true, revision: 3 });
  await act(() => vi.advanceTimersByTimeAsync(9999));
  expect(list).toHaveBeenCalledTimes(1);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(list).toHaveBeenCalledTimes(2);
});

it('pauses hidden access-request reads and resumes without overlapping an unfinished read', async () => {
  vi.useFakeTimers();
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  let resolveRead: (value: AgentAccessRequest[]) => void = () => {};
  const list = vi
    .spyOn(accessRequests, 'list')
    .mockImplementationOnce(
      () =>
        new Promise<AgentAccessRequest[]>((resolve) => {
          resolveRead = resolve;
        }),
    )
    .mockResolvedValue([]);
  const { unmount } = renderHook(() =>
    useAccessRequests(request.agent_id, 'owner', true, false, 0),
  );
  await act(() => vi.advanceTimersByTimeAsync(10000));
  expect(list).not.toHaveBeenCalled();
  hidden.mockReturnValue(false);
  await act(async () => {
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  });
  await act(() => vi.advanceTimersByTimeAsync(10000));
  expect(list).toHaveBeenCalledTimes(1);
  hidden.mockReturnValue(true);
  await act(async () => {
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    resolveRead([]);
  });
  await act(() => vi.advanceTimersByTimeAsync(10000));
  expect(list).toHaveBeenCalledTimes(1);
  hidden.mockReturnValue(false);
  await act(async () => {
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  });
  expect(list).toHaveBeenCalledTimes(2);
  await act(() => vi.advanceTimersByTimeAsync(59999));
  expect(list).toHaveBeenCalledTimes(2);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(list).toHaveBeenCalledTimes(3);
  unmount();
  await act(async () => {
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  });
  await act(() => vi.advanceTimersByTimeAsync(10000));
  expect(list).toHaveBeenCalledTimes(3);
});
