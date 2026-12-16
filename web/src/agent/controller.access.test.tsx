import { act, renderHook, waitFor } from '@testing-library/react';
import { useState, type PropsWithChildren } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { QueryAuthorityEpoch, QueryIdentityReady } from '../data/queryIdentity';
import { agentClient } from '../test/agent';
import { useAgentController } from './controller';
import { useQueuedInputs } from './transport/queuedInputsStatus';
import { deferred, entry, reconciliationHarness } from './transport/queuedReconciliation.fixture';
import { json } from './transport/controller.fixture';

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

it('withdraws old queued evidence when the mounted transport changes authority epoch', async () => {
  vi.useFakeTimers();
  sessionStorage.clear();
  const h = reconciliationHarness();
  h.setRows([1]);
  let changeEpoch!: (epoch: number) => void;
  function Authority({ children }: PropsWithChildren) {
    const [epoch, update] = useState(1);
    changeEpoch = update;
    return <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>;
  }
  const onIdentityChange = vi.fn(() => false);
  const view = renderHook(() => useQueuedInputs(h.session, true, true, '0', onIdentityChange), {
    wrapper: Authority,
  });
  try {
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(view.result.current.items.map(({ commandId }) => commandId)).toEqual(['cmd_1']);
    const fresh = deferred<Response>();
    h.list.mockReturnValueOnce(fresh.promise);
    act(() => changeEpoch(2));
    expect(view.result.current.items).toEqual([]);
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(h.list).toHaveBeenCalledTimes(2);
    await act(async () => {
      fresh.resolve(
        json({
          object: 'cma.agent.queued_inputs',
          agent_id: 'agt_1',
          data: [entry(2)],
          next_after: null,
        }),
      );
    });
    expect(view.result.current.items.map(({ commandId }) => commandId)).toEqual(['cmd_2']);
    expect(onIdentityChange).not.toHaveBeenCalled();
  } finally {
    view.unmount();
    sessionStorage.clear();
  }
});

it('reattaches an accepted AG-UI turn after access recovery without sending it again', async () => {
  let runSignal: AbortSignal | undefined;
  const client = agentClient({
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
    ({ suspended }) => useAgentController(client, 'agt_1', { suspended }),
    { initialProps: { suspended: false } },
  );
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  const accepted = vi.fn();
  let sent!: Promise<void>;
  act(() => {
    sent = result.current.send('Continue this accepted turn', accepted);
  });
  await waitFor(() => expect(accepted).toHaveBeenCalledOnce());
  const retained = result.current.state;
  rerender({ suspended: true });
  await act(() => sent);
  expect(runSignal?.aborted).toBe(true);
  expect(result.current.state).toBe(retained);
  expect(result.current.inputAvailability.allowed).toBe(false);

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
    runAgent: vi.fn(),
    interruptAgent: vi.fn(),
    stopAgent: vi.fn(),
    deleteAgent: vi.fn(),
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
    ({ suspended }) => useAgentController(client, 'agt_1', { suspended }),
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
      await controller.send('Must not be sent');
      await controller.approve('approval', 'allow');
      await controller.interrupt();
      await controller.stop();
      await controller.delete();
    });
  }
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect([readAgent.mock.calls.length, readSandbox.mock.calls.length, streams.length]).toEqual(
    reads,
  );
  for (const mutation of [
    client.runAgent,
    client.interruptAgent,
    client.stopAgent,
    client.deleteAgent,
  ])
    expect(mutation).not.toHaveBeenCalled();

  rerender({ suspended: false });
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(result.current.state).toBe(captured.state);
  expect(readAgent).toHaveBeenCalledTimes(reads[0]!);
  expect(result.current.inputAvailability.allowed).toBe(true);
  await act(() => captured.send('Old callback must still be refused'));
  expect(client.runAgent).not.toHaveBeenCalled();
  await act(() => result.current.send('Fresh explicit message'));
  expect(client.runAgent).toHaveBeenCalledOnce();
  unmount();
});
