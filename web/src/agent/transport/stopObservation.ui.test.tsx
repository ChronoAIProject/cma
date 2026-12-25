import '../../test/connectedAccounts';
import { act, fireEvent, render, renderHook, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { sandboxFixture } from '../../test/hierarchy';
import { AgentSurface } from '../AgentSurface';
import { useAgentDraft } from '../draft';
import { connectionClient } from '../../connections/client';
import { deferred } from './load.test.fixture';
import { useAgentController } from '../controller';
import { stopUnavailable } from '../live';
import { CmaClientProvider } from '../../api/context';
import { binding, harness, item, json, page } from './controller.fixture';
import { commandStatus, controlReceipt, observation, queuedStatus } from './controls.fixture';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each([1, 3])(
  'keeps the original SSE and waits for the durable Stop of turn %i',
  async (turn) => {
    sessionStorage.clear();
    const h = harness();
    const target = { ...binding, turn_sequence: turn };
    const started = turn;
    const prefix =
      turn === 1
        ? []
        : [
            item(
              1,
              { type: 'turn_started', turn_sequence: 1 },
              { ...binding, response_id: 'resp_previous' },
            ),
            item(2, { type: 'turn_completed', turn_sequence: 1 }),
          ];
    h.snapshot.mockImplementation(async () =>
      json(
        page(
          [...prefix, item(started, { type: 'turn_started', turn_sequence: turn }, target)],
          started,
        ),
      ),
    );
    h.observe.mockImplementation(async (responseId) => json(observation(responseId, turn)));
    h.command
      .mockImplementationOnce(async () => json(queuedStatus(commandStatus(null, turn))))
      .mockImplementation(async () =>
        json({ ...commandStatus(null, turn, true), delivery: 'write_confirmed' }),
      );

    function View() {
      const controller = useAgentController(h.client, 'agt_1');
      return (
        <CmaClientProvider client={h.client}>
          <AgentSurface
            agentId="agt_1"
            controller={controller}

            onNavigate={vi.fn()}
          />
        </CmaClientProvider>
      );
    }
    const subscriptions = () =>
      h.fetch.mock.calls.filter(([url]) => String(url).includes('/events?'));
    const view = render(<View />);
    await waitFor(() => expect(h.streaming).toBe(true));
    const stop = await screen.findByRole('button', { name: 'Stop response' });
    const snapshots = h.snapshot.mock.calls.length;
    vi.useFakeTimers();
    await act(async () => fireEvent.click(stop));
    await act(() => vi.advanceTimersByTimeAsync(249));
    expect(h.command).toHaveBeenCalledOnce();
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(h.command).toHaveBeenCalledTimes(2);
    expect(h.control).toHaveBeenCalledOnce();
    expect(screen.getByRole('button', { name: 'Stopping response' })).toBeVisible();
    expect(
      screen.getAllByRole('status').filter((row) => row.textContent === 'Stopping…'),
    ).toHaveLength(1);
    expect(subscriptions()).toHaveLength(1);
    expect(h.cancel).not.toHaveBeenCalled();
    await act(() => vi.advanceTimersByTimeAsync(29_749));
    expect(screen.queryByRole('button', { name: 'Check status' })).not.toBeInTheDocument();
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(screen.getByRole('button', { name: 'Check status' })).toBeVisible();
    expect(
      screen.getByText('Interruption is not confirmed yet.', { selector: '[role="status"]' }),
    ).toBeVisible();
    expect(
      screen.getAllByRole('status').filter((row) => row.textContent === 'Stopping…'),
    ).toHaveLength(0);
    fireEvent.click(screen.getByRole('button', { name: 'View activity' }));
    expect(
      screen.getByText('The Stop request was delivered; the reply has not ended yet.'),
    ).toBeVisible();
    expect(h.command).toHaveBeenCalledTimes(2);
    expect(screen.getByRole('button', { name: 'Stopping response' })).toBeVisible();
    await act(async () => h.durable(started + 1, { type: 'turn_cancelled', turn_sequence: turn }));
    expect(screen.queryByRole('button', { name: 'Stopping response' })).not.toBeInTheDocument();
    expect(subscriptions()).toHaveLength(1);
    expect(h.snapshot).toHaveBeenCalledTimes(snapshots);
    expect(h.cancel).not.toHaveBeenCalled();
    view.unmount();
  },
);

it('checks the full durable history once and leaves a previously selected action inert', async () => {
  sessionStorage.clear();
  const h = harness();
  const start = item(1, { type: 'turn_started', turn_sequence: 1 }, binding);
  h.snapshot.mockImplementation(async () => json(page([start], 1)));
  h.command.mockImplementation(async () => json(queuedStatus()));
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  vi.useFakeTimers();
  await act(() => view.result.current.interrupt());
  await act(() => vi.advanceTimersByTimeAsync(30_000));
  expect(view.result.current.stop).toMatchObject({
    phase: 'stopping',
    overdue: true,
    delivery: 'pending',
  });
  const { continueStop } = view.result.current;
  const check = () => void continueStop!('reload');
  const snapshots = h.snapshot.mock.calls.length;
  const visibility = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  act(check);
  expect(h.snapshot).toHaveBeenCalledTimes(snapshots);
  visibility.mockReturnValue(false);
  h.snapshot.mockImplementation(async () =>
    json(page([start, item(2, { type: 'turn_completed', turn_sequence: 1 })], 2)),
  );
  await act(async () => {
    check();
    check();
  });
  expect(h.snapshot).toHaveBeenCalledTimes(snapshots + 1);
  expect(view.result.current.state).toMatchObject({
    conversation: { activeRunId: undefined, turnOutcomes: { '1': 'completed' } },
  });
  expect(view.result.current.stop).toEqual(stopUnavailable('idle'));
  act(check);
  expect(h.snapshot).toHaveBeenCalledTimes(snapshots + 1);
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.post).not.toHaveBeenCalled();
  view.unmount();
});

it('offers a read-only check after delivery failure and drops it when the sign-in changes', async () => {
  sessionStorage.clear();
  const h = harness();
  h.snapshot.mockImplementation(async () =>
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
  );
  h.command.mockImplementation(async () =>
    json({
      ...commandStatus(null),
      status: 'failed',
      failure: 'runtime_lost',
      delivery: 'runtime_lost',
    }),
  );
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  await act(() => view.result.current.interrupt());
  await waitFor(() => expect(view.result.current.stop).toEqual({ phase: 'failed' }));
  const { continueStop } = view.result.current;
  const check = () => void continueStop!('reload');
  const snapshots = h.snapshot.mock.calls.length;
  const commandReads = h.command.mock.calls.length;
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
  await act(async () => document.dispatchEvent(new Event('visibilitychange', { bubbles: true })));
  expect(view.result.current.stop).toEqual({ phase: 'failed' });
  h.currentUser.mockResolvedValue('someone-else');
  hidden.mockReturnValue(false);
  visibility.mockReturnValue('visible');
  await act(async () => document.dispatchEvent(new Event('visibilitychange', { bubbles: true })));
  await waitFor(() => expect(view.result.current.state.status).toBe('error'));
  expect(view.result.current.stop.phase).toBe('unavailable');
  act(check);
  expect(h.snapshot).toHaveBeenCalledTimes(snapshots);
  expect(h.command).toHaveBeenCalledTimes(commandReads);
  expect(h.control).toHaveBeenCalledOnce();
  view.unmount();
});

it('retains the deadline through a reload and gives a successor Stop its own window', async () => {
  sessionStorage.clear();
  const h = harness();
  h.snapshot.mockImplementation(async () =>
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
  );
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  vi.useFakeTimers();
  await act(() => view.result.current.interrupt());
  await act(() => vi.advanceTimersByTimeAsync(15_000));
  await act(async () => view.result.current.reload());
  const waiting = { phase: 'stopping', overdue: false };
  expect(view.result.current.stop).toMatchObject(waiting);
  await act(() => vi.advanceTimersByTimeAsync(14_999));
  expect(view.result.current.stop).toMatchObject(waiting);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(view.result.current.stop).toMatchObject({ phase: 'stopping', overdue: true });
  const { continueStop } = view.result.current;
  const oldCheck = () => void continueStop!('reload');
  const newTarget = {
    ...binding,
    response_id: 'resp_followup',
    command_id: 'cmd_followup',
    turn_sequence: 3,
  };
  await act(async () => {
    h.durable(2, {
      type: 'turn_failed',
      turn_sequence: 1,
      failure: { class: 'runtime', detail: 'Fixture failure' },
    });
    h.durable(3, { type: 'turn_started', turn_sequence: 3 }, newTarget);
  });
  expect(view.result.current.state).toMatchObject({
    conversation: { activeRunId: '3', responseBinding: { responseId: 'resp_followup' } },
  });
  expect(view.result.current.stop).toEqual({ phase: 'ready' });
  h.observe.mockImplementation(async (responseId) =>
    json(observation(responseId, 3, 10, newTarget.command_id)),
  );
  await act(() => view.result.current.interrupt());
  expect(view.result.current.stop).toMatchObject(waiting);
  const snapshots = h.snapshot.mock.calls.length;
  act(oldCheck);
  expect(h.snapshot).toHaveBeenCalledTimes(snapshots);
  expect(h.control).toHaveBeenCalledTimes(2);
  view.unmount();
});

it('honors Retry-After when an explicit Stop history check is throttled', async () => {
  sessionStorage.clear();
  const h = harness();
  h.snapshot.mockImplementation(async () =>
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
  );
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  await act(() => view.result.current.interrupt());
  await act(() => vi.advanceTimersByTimeAsync(30_000));
  const { continueStop } = view.result.current;
  const check = () => void continueStop!('reload');
  const read = vi.spyOn(h.client, 'readAgent');
  read.mockRejectedValueOnce(new ApiError(429, 'Busy', 'rate_limited', undefined, 10_000));
  await act(async () => check());
  // The conversation stays on the page while it is read again, and so does what is known of Stop.
  expect(view.result.current.state).toMatchObject({
    status: 'ready',
    historyUnavailable: true,
    historyRetryAt: Date.now() + 10_000,
    conversation: { activeRunId: '1' },
  });
  expect(view.result.current.stop).toMatchObject({ phase: 'stopping', overdue: true });
  const reads = read.mock.calls.length;
  act(() => {
    check();
    view.result.current.reload();
  });
  await act(() => vi.advanceTimersByTimeAsync(9999));
  expect(read).toHaveBeenCalledTimes(reads);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(read).toHaveBeenCalledTimes(reads + 1);
  expect(view.result.current.stop).toMatchObject({ phase: 'stopping', overdue: true });
  expect(h.control).toHaveBeenCalledOnce();
  view.unmount();
});

it.each(['live replay', 'Check status'] as const)(
  'keeps Stop pending and the next draft sendable without auto-sending through %s',
  async (path) => {
    vi.useFakeTimers();
    sessionStorage.clear();
    vi.mocked(connectionClient.check).mockResolvedValue({
      owner: 'alice',
      ready: true,
      checked_at: '2026-09-16T00:00:00Z',
      services: [],
    });
    const h = harness();
    h.client.readSandbox = async () => ({ ...sandboxFixture(), owner: 'alice' });
    function View() {
      const controller = useAgentController(h.client, 'agt_1', { viewerId: 'alice' });
      const draft = useAgentDraft(h.client, 'alice', 'agt_1');
      return (
        <CmaClientProvider client={h.client}>
          <AgentSurface
            agentId="agt_1"
            viewerId="alice"
            controller={controller}
            draft={draft}
            accessAuthorized
            lifecycleClient={h.client}
            onNavigate={vi.fn()}
          />
        </CmaClientProvider>
      );
    }
    const view = render(<View />);
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(h.streaming).toBe(true);
    const field = screen.getByRole('textbox', { name: 'Message' });
    const started = item(1, { type: 'turn_started', turn_sequence: 1 }, binding);
    h.snapshot.mockImplementation(async () => json(page([started], 1)));
    h.control.mockImplementation(async (responseId, init) =>
      json(
        {
          ...controlReceipt(responseId, JSON.parse(String(init?.body))),
          control: commandStatus(null),
        },
        202,
      ),
    );
    h.command.mockReturnValue(deferred<Response>().promise);
    await act(async () => h.durable(1, started.kind, binding));
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Stop response' })));
    const draft = 'Send once after the current turn ends';
    fireEvent.change(field, { target: { value: draft } });
    const snapshots = h.snapshot.mock.calls.length;
    const streams = () =>
      h.fetch.mock.calls.filter(([url]) => String(url).includes('/events?')).length;
    const check = async () =>
      act(async () => fireEvent.click(screen.getByRole('button', { name: 'Check status' })));
    const send = () => screen.queryByRole('button', { name: 'Send message' });

    await act(() => h.advanceWithHeartbeats(30_000));
    expect(send()).toBeEnabled();
    expect(streams()).toBe(1);
    expect(h.snapshot).toHaveBeenCalledTimes(snapshots);
    if (path === 'Check status') {
      await check();
      expect(send()).toBeEnabled();
      expect(h.snapshot).toHaveBeenCalledTimes(snapshots + 1);
    }
    await act(() => h.advanceWithHeartbeats(78_000));
    expect(send()).toBeEnabled();
    expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue(draft);
    const terminal = { type: 'turn_cancelled', turn_sequence: 1 } as const;
    if (path === 'Check status') {
      h.snapshot.mockImplementation(async () => json(page([started, item(2, terminal)], 2)));
      await check();
      expect(h.snapshot).toHaveBeenCalledTimes(snapshots + 2);
    } else {
      await act(async () => h.durable(2, terminal));
      expect(streams()).toBe(1);
      expect(h.snapshot).toHaveBeenCalledTimes(snapshots);
    }
    expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue(draft);
    expect(send()).toBeEnabled();
    expect(h.post).not.toHaveBeenCalled();
    await act(async () => fireEvent.click(send()!));
    expect(h.post).toHaveBeenCalledOnce();
    expect(JSON.parse(String(h.post.mock.calls[0]![0]?.body)).input).toBe(draft);
    expect(h.control).toHaveBeenCalledOnce();
    view.unmount();
  },
);
