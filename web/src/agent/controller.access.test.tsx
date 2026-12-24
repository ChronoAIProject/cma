import { act, renderHook, waitFor } from '@testing-library/react';
import { useState, type PropsWithChildren } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { QueryAuthorityEpoch, QueryIdentityReady } from '../data/queryIdentity';
import { agentClient } from '../test/agent';
import { useAgentController } from './controller';
import { olderProtocol } from './olderProtocol.fixture';

beforeEach(() => sessionStorage.clear());
afterEach(() => vi.useRealTimers());

it('opens the same mounted Agent when its authority becomes ready', async () => {
  const client = agentClient();
  const readAgent = vi.spyOn(client, 'readAgent');
  const readSandbox = vi.spyOn(client, 'readSandbox');
  let setReady!: (ready: boolean) => void;
  function Authority({ children }: PropsWithChildren) {
    const [ready, update] = useState(false);
    setReady = update;
    return (
      <QueryAuthorityEpoch value={1}>
        <QueryIdentityReady value={ready}>{children}</QueryIdentityReady>
      </QueryAuthorityEpoch>
    );
  }
  const view = renderHook(() => useAgentController(client, 'agt_1'), { wrapper: Authority });
  try {
    await act(async () => {});
    expect(readAgent).not.toHaveBeenCalled();
    expect(readSandbox).not.toHaveBeenCalled();
    act(() => setReady(true));
    await waitFor(() => expect(view.result.current.state.status).toBe('ready'));
    expect(readAgent).toHaveBeenCalledExactlyOnceWith(
      'agt_1',
      expect.objectContaining({ signal: expect.any(AbortSignal) }),
    );
  } finally {
    view.unmount();
  }
});

it('reattaches an accepted AG-UI turn after access recovery without sending it again', async () => {
  let runSignal: AbortSignal | undefined;
  const client = agentClient({
    ...olderProtocol(),
    runAgent: vi.fn(
      async (_request, options) =>
        new Promise<void>((resolve) => {
          runSignal = options.signal;
          options.onEvent({ type: 'RUN_STARTED', threadId: 'agt_1', runId: '5', cursor: 5 });
          options.signal!.addEventListener('abort', () => resolve(), { once: true });
        }),
    ),
  });
  const replay = vi.spyOn(client, 'replayAgent');
  const { result, rerender, unmount } = renderHook(
    ({ suspended }) => useAgentController(client, 'agt_1', { viewerId: 'alice', suspended }),
    { initialProps: { suspended: false } },
  );
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  const accepted = vi.fn();
  act(() => {
    result.current.messages.send('Continue this accepted turn', undefined, accepted);
  });
  await waitFor(() => expect(accepted).toHaveBeenCalledOnce());
  const retained = result.current.state;
  rerender({ suspended: true });
  expect(result.current.state).toBe(retained);
  expect(result.current.inputAvailability.allowed).toBe(false);
  // Nobody reads this answer any more. What is left comes with the stream.
  await waitFor(() => expect(runSignal?.aborted).toBe(true));

  rerender({ suspended: false });
  await waitFor(() =>
    expect(replay).toHaveBeenLastCalledWith('agt_1', expect.objectContaining({ after: 5 })),
  );
  expect(result.current.state).toMatchObject({
    status: 'ready',
    conversation: { activeRunId: '5', cursor: 5 },
  });
  expect(client.runAgent).toHaveBeenCalledOnce();
  expect(accepted).toHaveBeenCalledOnce();
  unmount();
});

it('retains the rendered snapshot while suspending runtime reads and both current and captured actions', async () => {
  vi.useFakeTimers();
  const streams: AbortSignal[] = [];
  const client = agentClient({
    ...olderProtocol(),
    runAgent: vi.fn(),
    interruptAgent: vi.fn(),
    replayAgent: vi.fn(
      async (_id, options) =>
        new Promise<void>((resolve) => {
          streams.push(options.signal!);
          options.signal!.addEventListener('abort', () => resolve(), { once: true });
        }),
    ),
  });
  const readAgent = vi.spyOn(client, 'readAgent');
  const readSandbox = vi.spyOn(client, 'readSandbox');
  const { result, rerender, unmount } = renderHook(
    ({ suspended }) => useAgentController(client, 'agt_1', { viewerId: 'alice', suspended }),
    { initialProps: { suspended: false } },
  );
  await act(() => vi.advanceTimersByTimeAsync(0));
  const captured = result.current;
  expect(captured.state.status).toBe('ready');
  rerender({ suspended: true });
  expect(result.current.state).toBe(captured.state);
  expect(result.current.inputAvailability.allowed).toBe(false);
  expect(result.current.resourceAvailability.state).toBe('unavailable');
  expect(result.current.controlsUnavailable).toBe(true);
  expect(streams.length).toBeGreaterThan(0);
  expect(streams.every((signal) => signal.aborted)).toBe(true);
  const reads = [readAgent.mock.calls.length, readSandbox.mock.calls.length, streams.length];
  for (const controller of [captured, result.current]) {
    await act(async () => {
      expect(controller.messages.send('Must not be sent')).toBe(false);
      await controller.approve('approval', 'allow');
      await controller.interrupt();
    });
  }
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect([readAgent.mock.calls.length, readSandbox.mock.calls.length, streams.length]).toEqual(
    reads,
  );
  for (const mutation of [client.runAgent, client.interruptAgent])
    expect(mutation).not.toHaveBeenCalled();

  rerender({ suspended: false });
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(result.current.state).toBe(captured.state);
  expect(readAgent).toHaveBeenCalledTimes(reads[0]!);
  expect(result.current.inputAvailability.allowed).toBe(true);
  await act(async () => {
    expect(result.current.messages.send('Fresh explicit message')).toBe(true);
    await vi.advanceTimersByTimeAsync(0);
  });
  expect(client.runAgent).toHaveBeenCalledOnce();
  unmount();
});
