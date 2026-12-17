import { ApiError, type AgentBrowserClient, type BrowserObservation } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { renderHookWithQueryClient } from '../../test/query';
import { useBrowserObservation } from './browserObservation';

const empty: BrowserObservation = {
  agent_id: 'agent',
  runtime_incarnation: 'runtime',
  context_id: 'fixture-context',
  state: 'ready',
  location: 'about:blank',
  frame: null,
  observers: 1,
  captures: 0,
  bytes: 0,
  min_interval_ms: 1000,
  fresh_for_ms: 3000,
  max_frame_bytes: 1024,
  max_observers: 2,
};

it('discards an empty or pending lease when its owner changes and releases it on unmount', async () => {
  let finish!: (value: BrowserObservation) => void;
  const read = vi
    .fn<AgentBrowserClient['read']>()
    .mockResolvedValueOnce(empty)
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
  const release = vi.fn<AgentBrowserClient['release']>().mockResolvedValue(empty);
  const api: AgentBrowserClient = { read, release, configure: vi.fn() };
  const hook = renderHookWithQueryClient(
    ({ viewer }) => useBrowserObservation(api, 'agent', 'runtime', true, viewer),
    { initialProps: { viewer: 'owner-a' } },
  );
  expect(hook.result.current).toBeUndefined();
  await waitFor(() =>
    expect(hook.result.current).toMatchObject({ state: 'ready', frame: undefined }),
  );
  hook.rerender({ viewer: 'owner-b' });
  expect(hook.result.current).toBeUndefined();
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  const signal = read.mock.calls[1]?.[2]?.signal;
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => finish(empty));
  expect(release).toHaveBeenCalledTimes(2);
  expect(hook.result.current).toBeUndefined();
});

it('reports a permanent refusal and waits for a new scope before reading again', async () => {
  const read = vi
    .fn<AgentBrowserClient['read']>()
    .mockRejectedValueOnce(new ApiError(403, 'Fixture forbidden'))
    .mockResolvedValueOnce(empty);
  const api: AgentBrowserClient = {
    read,
    release: vi.fn<AgentBrowserClient['release']>().mockResolvedValue(empty),
    configure: vi.fn(),
  };
  const hook = renderHookWithQueryClient(
    ({ viewer }) => useBrowserObservation(api, 'agent', 'runtime', true, viewer),
    { initialProps: { viewer: 'owner-a' } },
  );
  await waitFor(() => expect(hook.result.current?.state).toBe('forbidden'));
  expect(hook.result.current?.frame).toBeUndefined();
  expect(read).toHaveBeenCalledTimes(1);
  hook.rerender({ viewer: 'owner-b' });
  await waitFor(() => expect(hook.result.current?.state).toBe('ready'));
  expect(read).toHaveBeenCalledTimes(2);
});
