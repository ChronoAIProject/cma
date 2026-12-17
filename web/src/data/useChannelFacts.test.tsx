import { ApiError, createClient, type AgentChannelUsage } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useChannelFacts } from './useChannelFacts';

const fact = { active: false, has_history: false, first_used_at: null, last_used_at: null };

it('deduplicates active requests and returns partial facts when a resource is refused', async () => {
  const sdk = createClient({ fetch: vi.fn() });
  const read = vi
    .spyOn(sdk.agents, 'channelUsage')
    .mockResolvedValueOnce({ agent_id: 'agt_first', channel_usage: fact })
    .mockRejectedValueOnce(new ApiError(403, 'Access denied'));
  const { result } = renderHook(() =>
    useChannelFacts(sdk, ['agt_second', 'agt_first', 'agt_first']),
  );
  expect(result.current.size).toBe(0);
  await waitFor(() =>
    expect([...result.current]).toEqual([
      ['agt_first', fact],
      ['agt_second', undefined],
    ]),
  );
  expect(read.mock.calls.map(([id]) => id)).toEqual(['agt_first', 'agt_second']);
});

it('keeps settled idle facts without polling, then reads again for a different scope', async () => {
  vi.useFakeTimers();
  try {
    const sdk = createClient({ fetch: vi.fn() });
    const read = vi.spyOn(sdk.agents, 'channelUsage').mockResolvedValue({
      agent_id: 'agt_first',
      channel_usage: fact,
    });
    const hook = renderHook(({ scope }) => useChannelFacts(sdk, ['agt_first'], true, scope), {
      initialProps: { scope: 'initial' },
    });
    await act(async () => {});
    await act(() => vi.advanceTimersByTimeAsync(120_000));
    expect(hook.result.current.get('agt_first')).toEqual(fact);
    expect(read).toHaveBeenCalledOnce();
    hook.rerender({ scope: 'selected' });
    await act(async () => {});
    expect(read).toHaveBeenCalledTimes(2);
    hook.unmount();
  } finally {
    vi.useRealTimers();
  }
});

it('withdraws prior facts during a scope change and retries a failed row in the new scope', async () => {
  const sdk = createClient({ fetch: vi.fn() });
  const read = vi
    .spyOn(sdk.agents, 'channelUsage')
    .mockResolvedValueOnce({ agent_id: 'agt_first', channel_usage: fact })
    .mockRejectedValueOnce(new ApiError(503, 'Try again'))
    .mockResolvedValueOnce({ agent_id: 'agt_first', channel_usage: fact });
  const hook = renderHook(({ scope }) => useChannelFacts(sdk, ['agt_first'], true, scope), {
    initialProps: { scope: 'former' },
  });
  await waitFor(() => expect(hook.result.current.get('agt_first')).toEqual(fact));
  hook.rerender({ scope: 'current' });
  expect(hook.result.current.size).toBe(0);
  await waitFor(() => expect(hook.result.current.has('agt_first')).toBe(true));
  expect(hook.result.current.get('agt_first')).toBeUndefined();
  hook.rerender({ scope: 'refreshed' });
  await waitFor(() => expect(hook.result.current.get('agt_first')).toEqual(fact));
  expect(read).toHaveBeenCalledTimes(3);
});

it('does not read any other row when an unmounted batch receives late replies', async () => {
  const sdk = createClient({ fetch: vi.fn() });
  const releases = new Map<string, (value: AgentChannelUsage) => void>();
  const read = vi.spyOn(sdk.agents, 'channelUsage').mockImplementation(
    (id) =>
      new Promise((resolve) => {
        releases.set(id, resolve);
      }),
  );
  const hook = renderHook(() =>
    useChannelFacts(sdk, ['agt_a', 'agt_b', 'agt_c', 'agt_d', 'agt_e']),
  );
  await waitFor(() => expect(read).toHaveBeenCalledTimes(4));
  hook.unmount();
  expect(read.mock.calls.every(([, options]) => options?.signal?.aborted)).toBe(true);
  await act(async () => {
    for (const [id, finish] of releases) finish({ agent_id: id, channel_usage: fact });
  });
  expect(read.mock.calls.map(([id]) => id)).toEqual(['agt_a', 'agt_b', 'agt_c', 'agt_d']);
});
