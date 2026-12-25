import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { observation } from './controls.fixture';
import { useAgentController } from '../controller';
import { onScreen, stopView, type WaitingMessage } from '../live';
import { queuedReceipt } from './queued.fixture';
import {
  accepted,
  at,
  binding,
  cursor,
  harness,
  interruptWith,
  item,
  json,
  page,
  queuedPage,
} from './controller.fixture';

beforeEach(() => sessionStorage.clear());

it('refuses to resume after an account change during EOF recovery', async () => {
  const h = harness();
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.streaming).toBe(true));
  await act(async () => h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding));
  h.currentUser.mockResolvedValue('bob');
  await act(async () => h.end());
  await waitFor(() => expect(view.result.current.state.status).toBe('error'));
  expect(view.result.current.state).not.toHaveProperty('conversation');
  expect(h.fetch.mock.calls.filter(([url]) => String(url).includes('/events?'))).toHaveLength(1);
  expect(h.post).not.toHaveBeenCalled();
  view.unmount();
});

it.each(['Stop', 'Interrupt + Send', 'Remove queued', 'Complete'] as const)(
  'resumes a tool-active Agent after EOF without repeating %s',
  async (action) => {
    const h = harness();
    const original = { ...binding, response_id: 'resp_active', command_id: 'cmd_active' };
    h.observe.mockImplementation(async () =>
      json(observation(original.response_id, 1, 10, original.command_id)),
    );
    const view = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() =>
      expect(h.streaming && view.result.current.inputAvailability.allowed).toBe(true),
    );
    await act(async () => {
      h.durable(1, { type: 'turn_started', turn_sequence: 1 }, original);
      h.durable(2, {
        type: 'tool_started',
        call_id: 'read',
        title: 'Read files',
        kind: 'read',
        status: 'running',
      });
    });
    const accepted = vi.fn();
    if (action === 'Stop') await act(() => view.result.current.interrupt());
    if (action === 'Interrupt + Send') {
      const target = { turn: '1', responseId: 'resp_active' };
      await act(async () => {
        await interruptWith(view.result.current.messages, 'Continue', accepted, target);
      });
      await waitFor(() => expect(accepted).toHaveBeenCalledOnce());
    }
    if (action === 'Remove queued') {
      h.listQueued.mockImplementation(async () => json(queuedPage()));
      h.cancelQueued.mockImplementation(async (id, init) => {
        h.listQueued.mockImplementation(async () => json({ ...queuedPage(), data: [] }));
        return json(queuedReceipt(id, JSON.parse(String(init?.body))));
      });
      act(() => {
        view.result.current.messages.send('Cancel this waiting message', undefined, accepted);
      });
      const waiting = () => onScreen(view.result.current.input).waiting;
      await waitFor(() => expect(waiting()).toHaveLength(1));
      const [{ delivery, waiting: row }] = waiting() as [WaitingMessage];
      if (delivery.phase !== 'accepted') throw new Error('Expected an accepted message');
      await act(async () => {
        await view.result.current.messages.change(delivery.commandId, { revision: row.revision });
      });
      expect(waiting()).toEqual([]);
    }
    const reads = () => h.fetch.mock.calls.filter(([url]) => String(url).includes('/events?'));
    const before = reads().length;
    await act(async () => h.end());
    await waitFor(() => expect(reads()).toHaveLength(before + 1));
    expect(String(reads().at(-1)![0])).toContain(cursor(2));
    expect(reads().at(-1)![1]?.method).toBe('GET');
    const stopped = action === 'Stop' || action === 'Interrupt + Send';
    await act(async () => {
      h.durable(3, { type: 'tool_updated', call_id: 'read', title: null, status: 'completed' });
      h.durable(4, { type: stopped ? 'turn_cancelled' : 'turn_completed', turn_sequence: 1 });
    });
    expect(view.result.current.state).toMatchObject({
      conversation: {
        cursor: 4,
        activeRunId: undefined,
        turnOutcomes: { '1': stopped ? 'interrupted' : 'completed' },
        toolCalls: [{ id: 'read', status: 'completed' }],
      },
    });
    expect(view.result.current.actionError).toBeUndefined();
    const removed = action === 'Remove queued';
    expect(accepted).toHaveBeenCalledTimes(action === 'Interrupt + Send' || removed ? 1 : 0);
    expect(h.post).toHaveBeenCalledTimes(removed ? 1 : 0);
    expect(h.cancelQueued).toHaveBeenCalledTimes(removed ? 1 : 0);
    expect(h.interrupt).toHaveBeenCalledTimes(action === 'Interrupt + Send' ? 1 : 0);
    expect(h.control).toHaveBeenCalledTimes(action === 'Stop' ? 1 : 0);
    expect(h.client.runAgent).not.toHaveBeenCalled();
    view.unmount();
  },
);

it('keeps an accepted message across access suspension and resumes observation without resubmitting', async () => {
  const h = harness();
  const { result, rerender, unmount } = renderHook(
    ({ suspended }) => useAgentController(h.client, 'agt_1', { suspended }),
    { initialProps: { suspended: false } },
  );
  await waitFor(() => expect(h.streaming && result.current.inputAvailability.allowed).toBe(true));
  const onAccepted = vi.fn();
  act(() => {
    expect(result.current.messages.send('Exact retained input', undefined, onAccepted)).toBe(true);
  });
  await waitFor(() => expect(onAccepted).toHaveBeenCalledExactlyOnceWith('cmd_1'));
  await act(async () => h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding));
  const { state, input } = result.current;
  rerender({ suspended: true });
  expect(result.current.state).toBe(state);
  expect(result.current.input.messages).toEqual(input.messages);
  expect(result.current.input.blocked).toBe('checking-access');
  expect(result.current.inputAvailability.allowed).toBe(false);

  rerender({ suspended: false });
  const streams = () => h.fetch.mock.calls.filter(([url]) => String(url).includes('/events?'));
  await waitFor(() => expect(streams()).toHaveLength(2));
  expect(
    new URL(String(streams()[1]![0]), 'https://cma.example').searchParams.get('after_cursor'),
  ).toBe(cursor(1));
  await act(async () =>
    h.durable(2, { type: 'message', role: 'assistant', content: 'Continued accepted turn' }),
  );
  expect(result.current.state).toMatchObject({
    conversation: { messages: [expect.objectContaining({ content: 'Continued accepted turn' })] },
  });
  expect(h.post).toHaveBeenCalledOnce();
  expect(onAccepted).toHaveBeenCalledOnce();
  expect(h.client.runAgent).not.toHaveBeenCalled();
  unmount();
});

it('keeps rich observation alive while a message is on its way and settles only on the receipt', async () => {
  const h = harness();
  let resolve!: (response: Response) => void;
  h.post.mockReturnValueOnce(
    new Promise((done) => {
      resolve = done;
    }),
  );
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.streaming && result.current.inputAvailability.allowed).toBe(true));
  const onAccepted = vi.fn();
  const phases = () => result.current.input.messages.map(({ delivery }) => delivery.phase);
  act(() => {
    result.current.messages.send('Inspect files', undefined, onAccepted);
  });
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  await act(async () => {
    h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding);
    h.durable(2, {
      type: 'tool_started',
      call_id: 'read',
      title: 'Read files',
      kind: 'read',
      status: 'running',
    });
    h.live('reasoning_summary_delta', 'Checking the files', 2);
  });
  expect(result.current.state).toMatchObject({
    status: 'ready',
    conversation: {
      activeRunId: '1',
      activeRunStartedAt: at,
      toolCalls: [expect.objectContaining({ id: 'read', status: 'running' })],
      reasoning: [expect.objectContaining({ content: 'Checking the files' })],
    },
  });
  expect(phases()).toEqual(['sending']);
  expect(onAccepted).not.toHaveBeenCalled();
  expect(h.cancel).not.toHaveBeenCalled();
  await act(async () => resolve(accepted()));
  await waitFor(() => expect(onAccepted).toHaveBeenCalledOnce());
  expect(phases()).toEqual(['accepted']);
  expect(h.cancel).not.toHaveBeenCalled();
  await act(async () => {
    h.durable(3, { type: 'tool_updated', call_id: 'read', status: 'completed', title: null });
    h.live('text_delta', 'The files are ready.', 3);
    h.durable(4, { type: 'message', role: 'assistant', content: 'The files are ready.' });
    h.durable(5, { type: 'turn_completed', turn_sequence: 1 });
  });
  expect(result.current.state).toMatchObject({
    status: 'ready',
    conversation: {
      cursor: 5,
      activeRunId: undefined,
      reasoning: [],
      messages: [expect.objectContaining({ content: 'The files are ready.', status: 'complete' })],
      toolCalls: [expect.objectContaining({ id: 'read', status: 'completed' })],
    },
  });
  expect(h.client.runAgent).not.toHaveBeenCalled();
  expect(h.client.replayAgent).not.toHaveBeenCalled();
  unmount();
});

it('waits for every snapshot page before tailing, preserving legacy turn control unavailability', async () => {
  const h = harness();
  h.snapshot.mockResolvedValueOnce(
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 })], 2, 1)),
  );
  let finish!: (response: Response) => void;
  h.snapshot.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.snapshot).toHaveBeenCalledTimes(2));
  expect(h.streaming).toBe(false);
  await act(async () =>
    finish(
      json(
        page(
          [
            item(2, {
              type: 'tool_started',
              call_id: 'legacy',
              title: 'Legacy call',
              kind: 'read',
              status: 'completed',
            }),
          ],
          2,
        ),
      ),
    ),
  );
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  expect(result.current.controlsUnavailable).toBe(true);
  expect(result.current.state).toMatchObject({
    status: 'ready',
    conversation: {
      activeRunStartedAt: at,
      toolCalls: [expect.objectContaining({ id: 'legacy', status: 'completed' })],
    },
  });
  // The button is disabled and gives the reason, so a press starts nothing that has to fail.
  expect(stopView(result.current.stop)).toMatchObject({
    enabled: false,
    text: 'Stop is unavailable because this turn has no bound response.',
  });
  await act(() => result.current.interrupt());
  expect(result.current.actionError).toBeUndefined();
  expect(h.client.interruptAgent).not.toHaveBeenCalled();
  unmount();
});
