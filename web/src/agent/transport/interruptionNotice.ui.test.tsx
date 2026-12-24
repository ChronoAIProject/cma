import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../../api/context';
import { connectionClient } from '../../connections/client';
import { accessRequests } from '../accessRequests';
import { AgentSurface } from '../AgentSurface';
import { useAgentController } from '../controller';
import { renderWatchingCancellations } from './cancellationNotice.fixture';
import { queuedReceipt } from './queued.fixture';
import { commandStatus } from './controls.fixture';
import { deferred } from './load.test.fixture';
import type { CmaWebClient } from '../../api/client';
import { agentClient } from '../../test/agent';
import type { AgentLiveEvent } from '../../api/types';
import { binding, harness, item, json, page, queuedPage } from './controller.fixture';

beforeEach(() => {
  sessionStorage.clear();
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'alice',
    ready: true,
    checked_at: '2026-10-16T00:00:00Z',
    services: [],
  });
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
});
afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

function Agent({ client }: { client: CmaWebClient }) {
  const controller = useAgentController(client, 'agt_1', { viewerId: 'alice' });
  return (
    <CmaClientProvider client={client}>
      <AgentSurface
        agentId="agt_1"
        viewerId="alice"
        lifecycleClient={client}
        controller={controller}
        onNavigate={() => {}}
      />
    </CmaClientProvider>
  );
}

it('reads feedback for completed answers, not tools or the interrupted turn', async () => {
  const h = harness();
  const readMessageFeedback = vi.fn(async () => []);
  const client = { ...h.client, readMessageFeedback, setMessageFeedback: vi.fn() };
  render(<Agent client={client} />);
  await waitFor(() => expect(h.streaming).toBe(true));
  await act(async () => h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding));
  await act(async () =>
    h.durable(2, {
      type: 'tool_started',
      call_id: 'read',
      kind: 'read',
      title: 'Read file',
      status: 'running',
    }),
  );
  await act(async () =>
    h.durable(3, { type: 'tool_updated', call_id: 'read', status: 'completed', title: null }),
  );
  await act(async () => h.durable(4, { type: 'turn_cancelled', turn_sequence: 1 }));
  await act(async () => {
    h.durable(5, { type: 'turn_started', turn_sequence: 5 });
    h.durable(6, { type: 'message', role: 'assistant', content: 'First answer' });
  });
  expect(readMessageFeedback).not.toHaveBeenCalled();
  await act(async () => h.durable(7, { type: 'turn_completed', turn_sequence: 5 }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Helpful' })).toBeEnabled());
  expect(readMessageFeedback).toHaveBeenCalledOnce();
  await act(async () => h.durable(8, { type: 'turn_started', turn_sequence: 8 }));
  await act(async () =>
    h.durable(9, { type: 'message', role: 'assistant', content: 'Second answer' }),
  );
  expect(readMessageFeedback).toHaveBeenCalledOnce();
  await act(async () => h.durable(10, { type: 'turn_completed', turn_sequence: 8 }));
  await waitFor(() => expect(readMessageFeedback).toHaveBeenCalledTimes(2));
  await act(async () => h.durable(11, { type: 'conversation_available' }));
  await waitFor(() => expect(readMessageFeedback).toHaveBeenCalledTimes(3));
  await act(async () => h.durable(11, { type: 'conversation_available' }));
  expect(readMessageFeedback).toHaveBeenCalledTimes(3);
});

it.each(['Stop', 'Interrupt with message'] as const)(
  'keeps cancellation notices out of every render during %s and snapshot replay',
  async (action) => {
    const h = harness();
    const history = [
      item(1, { type: 'turn_started', turn_sequence: 1 }, binding),
      item(2, { type: 'message', role: 'user', content: 'Original question' }),
      item(3, {
        type: 'plan_set',
        entries: [{ title: 'Read the request', status: 'in_progress' }],
      }),
    ];
    h.snapshot.mockImplementation(async () => json(page(history, history.length)));
    const replacement = 'Use the second example';
    const flashes: string[] = [];
    const mount = (phase: string) =>
      renderWatchingCancellations(<Agent client={h.client} />, flashes, phase);
    const view = mount('live');
    await screen.findByText('Current step 1: Read the request');
    await waitFor(() => expect(h.streaming).toBe(true));
    if (action === 'Stop') {
      await userEvent.click(screen.getByRole('button', { name: 'Stop response' }));
      await waitFor(() => expect(h.control).toHaveBeenCalledOnce());
    } else {
      await userEvent.click(screen.getByRole('button', { name: 'Steering mode: Queue' }));
      await userEvent.click(screen.getByRole('menuitemradio', { name: /Interrupt/ }));
      fireEvent.change(screen.getByRole('textbox', { name: 'Message' }), {
        target: { value: replacement },
      });
      const interrupt = screen.getByRole('button', { name: action });
      await waitFor(() => expect(interrupt).toBeEnabled());
      fireEvent.click(interrupt);
      await waitFor(() => expect(h.interrupt).toHaveBeenCalledOnce());
      expect(JSON.parse(String(h.interrupt.mock.lastCall![1]?.body))).toMatchObject({
        text: replacement,
        turn_sequence: 1,
      });
    }
    const terminal = { type: 'turn_cancelled', turn_sequence: 1 };
    history.push(item(4, terminal));
    await act(async () => h.durable(4, terminal));
    expect(await screen.findByRole('button', { name: 'View plan' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    if (action !== 'Stop') {
      const next = { type: 'turn_started', turn_sequence: 5 };
      const receipt = {
        response_id: 'resp_interrupted_next',
        command_id: 'cmd_interrupted_next',
        turn_sequence: 5,
      };
      const message = { type: 'message', role: 'user', content: replacement };
      const recordedMessage = { ...item(6, message), message_command_id: receipt.command_id };
      history.push(item(5, next, receipt), recordedMessage);
      await act(async () => {
        h.durable(5, next, receipt);
        h.durable(6, message, null, receipt.command_id);
      });
      expect(await screen.findAllByText(replacement, { selector: 'p' })).toHaveLength(1);
    }
    view.unmount();
    mount('replay');
    expect(await screen.findByText('Original question', { selector: 'p' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'View plan' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    if (action !== 'Stop')
      expect(screen.getAllByText(replacement, { selector: 'p' })).toHaveLength(1);
    expect(flashes, flashes.join('\n')).toEqual([]);
  },
);

it('removes a queued input without a notice while its separate turn keeps streaming', async () => {
  const h = harness();
  const flashes: string[] = [];
  const queuedText = 'Read the summary next';
  const gate = deferred<void>();
  h.listQueued.mockImplementation(async () => json(queuedPage(queuedText)));
  h.snapshot.mockImplementation(async () =>
    json(
      page(
        [
          item(
            1,
            { type: 'turn_started', turn_sequence: 1 },
            { ...binding, response_id: 'resp_active', command_id: 'cmd_active' },
          ),
        ],
        1,
      ),
    ),
  );
  h.cancelQueued.mockImplementation(async (id, init) => {
    await gate.promise;
    h.listQueued.mockImplementation(async () => json({ ...queuedPage(), data: [] }));
    return json(queuedReceipt(id, JSON.parse(String(init?.body))));
  });
  const view = renderWatchingCancellations(<Agent client={h.client} />, flashes, 'queue');
  const remove = await screen.findByRole('button', { name: 'Remove queued message 1' });
  expect(screen.getByText(queuedText)).toBeVisible();
  // The list is there before the Sandbox has said that it takes a change.
  await waitFor(() => expect(remove).toBeEnabled());
  fireEvent.click(remove);
  await waitFor(() => expect(h.cancelQueued).toHaveBeenCalledOnce());
  await act(async () => h.live('text_delta', 'Still working on the first request.', 1));
  expect(await screen.findByText('Still working on the first request.')).toBeVisible();
  await act(async () => gate.resolve());
  expect(flashes).toEqual([]);
  await waitFor(() => expect(screen.queryByText(queuedText)).toBeNull());
  expect(screen.getByRole('button', { name: 'Stop response' })).toBeEnabled();
  expect(h.control).not.toHaveBeenCalled();
  view.unmount();
  const lookup = vi.fn(async () => json({ ...commandStatus('resp_1'), status: 'cancelled' }));
  const fetch = h.fetch.getMockImplementation()!;
  h.fetch.mockImplementation((url, init) =>
    String(url).endsWith('/commands/cmd_1') ? lookup() : fetch(url, init),
  );
  const listsBeforeReopen = h.listQueued.mock.calls.length;
  renderWatchingCancellations(<Agent client={h.client} />, flashes, 'reopen');
  await waitFor(() => expect(h.listQueued).toHaveBeenCalledTimes(listsBeforeReopen + 1));
  await screen.findByRole('button', { name: 'Stop response' });
  expect(lookup).not.toHaveBeenCalled();
  expect(screen.queryByText(queuedText)).toBeNull();
  expect(flashes).toEqual([]);
});

it.each(['RUN_FINISHED', 'RUN_ERROR'])('keeps legacy streaming Stop silent on %s', async (type) => {
  const flashes: string[] = [];
  let publish!: (event: AgentLiveEvent) => void;
  const interruptAgent = vi.fn();
  const client = agentClient({
    interruptAgent,
    replayAgent: async (_id, { onEvent, signal }) => {
      publish = onEvent;
      await new Promise<void>((resolve) =>
        signal?.addEventListener('abort', () => resolve(), { once: true }),
      );
    },
  });
  renderWatchingCancellations(<Agent client={client} />, flashes, 'AG-UI');
  await waitFor(() => expect(publish).toBeDefined());
  const target = { threadId: 'agt_1', runId: '9' };
  act(() => publish({ ...target, type: 'RUN_STARTED', cursor: 9 }));
  act(() =>
    publish({
      ...target,
      type: 'TEXT_MESSAGE_CONTENT',
      messageId: 'partial',
      delta: 'Partial explanation',
      'cma:live': true,
    }),
  );
  expect(await screen.findByText('Partial explanation')).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Stop response' }));
  await waitFor(() => expect(interruptAgent).toHaveBeenCalledOnce());
  act(() =>
    publish({
      ...target,
      type,
      cursor: 10,
      ...(type === 'RUN_ERROR'
        ? { code: 'owner', message: 'Message cancelled.' }
        : { outcome: { type: 'interrupt', interrupts: [] } }),
    }),
  );
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Stop response' })).toBeNull());
  expect(flashes).toEqual([]);
});
