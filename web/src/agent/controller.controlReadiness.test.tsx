import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { useAgentController } from './controller';
import {
  binding,
  cursor,
  harness,
  incarnation,
  item,
  json,
  page,
  queuedPage,
} from './transport/controller.fixture';
import { onScreen } from './live';
import { transcript } from './live/inputService.fixture';

const start = item(1, { type: 'turn_started', turn_sequence: 1 }, binding);
const question = item(2, { type: 'message', role: 'user', content: 'The first question' });
const answer = item(3, { type: 'message', role: 'assistant', content: 'The first answer' });
const oldApproval = item(2, {
  type: 'approval_requested',
  approval_id: 'old',
  action: 'Old approval',
  detail: null,
});
const failure = (message: string, status = 503) =>
  json(
    {
      error: {
        type: 'server_error',
        code: status === 503 ? 'agent_read_unavailable' : 'response_control_conflict',
        message,
        param: null,
      },
    },
    status,
  );
function opening(active = true, first = [start], last = [oldApproval]) {
  const h = harness();
  const through = first.length + 1;
  h.head.mockImplementation(async () =>
    json({
      object: 'cma.agent.event_head',
      schema_version: 1,
      agent_id: 'agt_1',
      incarnation,
      through_cursor: cursor(through),
      active_turn: active ? start : null,
    }),
  );
  let finish!: (value: Response) => void;
  const held = new Promise<Response>((resolve) => {
    finish = resolve;
  });
  h.snapshot
    .mockResolvedValueOnce(json(page(first, through, first.length)))
    .mockReturnValueOnce(held);
  return Object.assign(h, { finish: () => finish(json(page(last, through))) });
}
beforeEach(() => sessionStorage.clear());

it('uses the live target for Stop while later history is held, without replaying it on merge', async () => {
  const h = opening();
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.snapshot).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => {
    expect(view.result.current.inputAvailability.allowed).toBe(true);
    expect(view.result.current.stop).toEqual({ phase: 'ready' });
    expect(view.result.current.state).toMatchObject({
      historyLoading: true,
      conversation: {
        activeRunId: '1',
        responseBinding: { responseId: 'resp_1', commandId: 'cmd_1', turnSequence: 1 },
      },
    });
  });
  await act(() => view.result.current.interrupt());
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.control.mock.calls[0]![0]).toBe('resp_1');
  expect(JSON.parse(String(h.control.mock.calls[0]![1]!.body))).toMatchObject({
    turn_sequence: 1,
    command: { type: 'cancel' },
  });
  await act(async () => h.durable(3, { type: 'turn_cancelled', turn_sequence: 1 }));
  await waitFor(() =>
    expect(view.result.current.state).toMatchObject({
      historyLoading: true,
      conversation: { activeRunId: undefined, responseBinding: undefined },
    }),
  );
  await act(async () => h.finish());
  await waitFor(() => expect(view.result.current.state).toMatchObject({ historyLoading: false }));
  expect(view.result.current.state).toMatchObject({
    conversation: { activeRunId: undefined, responseBinding: undefined },
  });
  expect(h.control).toHaveBeenCalledOnce();
  view.unmount();
});

it('exposes only live approvals during hydration and never resurrects a resolved approval', async () => {
  const h = opening();
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.snapshot).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  expect(view.result.current.state).toMatchObject({ conversation: { approvals: [] } });
  await act(() => view.result.current.approve('old', 'allow'));
  expect(h.control).not.toHaveBeenCalled();
  await act(async () =>
    h.durable(3, {
      type: 'approval_requested',
      approval_id: 'live',
      action: 'New approval',
      detail: null,
    }),
  );
  await waitFor(() =>
    expect(view.result.current.state).toMatchObject({
      conversation: { approvals: [{ id: 'live' }] },
    }),
  );
  await act(() => view.result.current.approve('live', 'deny'));
  expect(h.control).toHaveBeenCalledOnce();
  expect(JSON.parse(String(h.control.mock.calls[0]![1]!.body)).command).toEqual({
    type: 'resolve_approval',
    approval_id: 'live',
    decision: 'deny',
  });
  await act(async () =>
    h.durable(4, { type: 'approval_resolved', approval_id: 'live', decision: 'deny' }),
  );
  await act(async () => h.finish());
  await waitFor(() => expect(view.result.current.state).toMatchObject({ historyLoading: false }));
  expect(view.result.current.state).toMatchObject({
    conversation: {
      approvals: [{ id: 'old' }, { id: 'live', decision: 'deny' }],
      responseBinding: { responseId: 'resp_1', commandId: 'cmd_1', turnSequence: 1 },
    },
  });
  const state = view.result.current.state;
  if (state.status !== 'ready') throw new Error('Expected hydrated Agent');
  expect(
    state.conversation.approvals
      .filter((request) => request.decision === undefined)
      .map((request) => request.id),
  ).toEqual(['old']);
  expect(h.control).toHaveBeenCalledOnce();
  view.unmount();
});

it.each([true, false])(
  'discovers and cancels a queued input before history finishes (active: %s)',
  async (active) => {
    const h = opening(active, [start, question], [answer]);
    h.listQueued.mockImplementation(async () => json(queuedPage()));
    // The text comes with the transcript, before the pages of the history.
    vi.mocked(h.client.readAgentTranscript).mockResolvedValue(
      transcript('agt_1', { items: [start, question] }, false),
    );
    const view = renderHook(() => useAgentController(h.client, 'agt_1', { viewerId: 'alice' }));
    const waiting = () => onScreen(view.result.current.input).waiting;
    await waitFor(() => expect(waiting()).toHaveLength(1));
    expect(view.result.current.state).toMatchObject({ historyLoading: true });
    const { delivery, waiting: row } = waiting()[0]!;
    h.listQueued.mockImplementation(async () =>
      json({ object: 'cma.agent.queued_inputs', agent_id: 'agt_1', data: [], next_after: null }),
    );
    if (delivery.phase !== 'accepted') throw new Error('Expected an accepted message');
    await act(async () => {
      await view.result.current.messages.change(delivery.commandId, { revision: row.revision });
    });
    expect(h.cancelQueued).toHaveBeenCalledOnce();
    await act(async () => h.finish());
    await waitFor(() => expect(view.result.current.state).toMatchObject({ historyLoading: false }));
    expect(waiting()).toEqual([]);
    expect(h.cancelQueued).toHaveBeenCalledOnce();
    view.unmount();
  },
);

it('keeps controls usable after a history-page failure while surfacing server refusal once', async () => {
  const h = opening();
  h.snapshot
    .mockReset()
    .mockResolvedValueOnce(json(page([start], 2, 1)))
    .mockResolvedValueOnce(failure('History unavailable'));
  h.control.mockImplementation(async () => failure('Target changed', 409));
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() =>
    expect(view.result.current.state).toMatchObject({ historyUnavailable: true }),
  );
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  await act(() => view.result.current.interrupt());
  expect(h.control).toHaveBeenCalledTimes(2);
  expect(h.controlLookup).toHaveBeenCalledOnce();
  expect(view.result.current.pendingControl).toBe(true);
  expect(view.result.current.stop).toMatchObject({ phase: 'needs_recovery', action: 'retry' });
  expect(view.result.current.actionError).toBeUndefined();
  expect(view.result.current.controlBaselineReady).toBe(true);
  view.unmount();
});

it('holds all controls when head fails until the complete history supplies a baseline', async () => {
  const h = opening();
  h.head.mockResolvedValue(failure('Head unavailable'));
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.snapshot).toHaveBeenCalledTimes(2));
  await act(() => view.result.current.interrupt());
  await act(() => view.result.current.approve('old', 'allow'));
  expect(h.control).not.toHaveBeenCalled();
  expect(h.listQueued).not.toHaveBeenCalled();
  await act(async () => h.finish());
  await waitFor(() => expect(view.result.current.controlBaselineReady).toBe(true));
  view.unmount();
});

it('revokes captured callbacks during access review', async () => {
  const h = opening();
  const view = renderHook(({ suspended }) => useAgentController(h.client, 'agt_1', { suspended }), {
    initialProps: { suspended: false },
  });
  await waitFor(() => expect(view.result.current.controlBaselineReady).toBe(true));
  const interrupt = view.result.current.interrupt;
  view.rerender({ suspended: true });
  expect(view.result.current.controlBaselineReady).toBe(false);
  await act(() => interrupt());
  await act(() => view.result.current.interrupt());
  expect(h.control).not.toHaveBeenCalled();
  view.unmount();
});

it('rejects a changed account before submitting a command during hydration', async () => {
  const h = opening();
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(view.result.current.controlBaselineReady).toBe(true));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  await waitFor(() => expect(h.streaming).toBe(true));
  h.currentUser.mockResolvedValue('bob');
  await act(() => view.result.current.interrupt());
  expect(view.result.current.state).toMatchObject({ status: 'error' });
  expect(view.result.current.controlBaselineReady).toBe(false);
  expect(h.control).not.toHaveBeenCalled();
  view.unmount();
});
