import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { connectionClient } from '../connections/client';
import { accessRequests } from './accessRequests';
import { AgentSurface } from './AgentSurface';
import { useAgentController } from './controller';
import { binding, harness, item, json, page } from './transport/controller.fixture';
import { renderWatchingCancellations } from './transport/cancellationNotice.fixture';
import { agentTransportJournal } from './transport/journal';
import { commandStatus, observation } from './transport/controls.fixture';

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

it.each([false, true])(
  'recovers lost interruption with its exact key/body and merges the NEW response command (reload: %s)',
  async (reload) => {
    const h = harness();
    const original = [
      item(1, { type: 'turn_started', turn_sequence: 1 }, binding),
      item(2, { type: 'message', role: 'user', content: 'Original user input' }),
    ];
    h.snapshot.mockImplementation(async () => json(page(original, 2)));
    h.interrupt.mockRejectedValueOnce(new TypeError('Interruption reply lost'));
    function Agent() {
      const controller = useAgentController(h.client, 'agt_1', { viewerId: 'alice' });
      return (
        <CmaClientProvider client={h.client}>
          <AgentSurface
            agentId="agt_1"
            viewerId="alice"
            lifecycleClient={h.client}
            controller={controller}

            onNavigate={() => {}}
          />
        </CmaClientProvider>
      );
    }
    const flashes: string[] = [];
    const view = renderWatchingCancellations(<Agent />, flashes, 'live');
    await waitFor(() => expect(h.streaming).toBe(true));
    const field = screen.getByRole('textbox', { name: 'Message' });
    await userEvent.click(screen.getByRole('button', { name: 'Steering mode: Queue' }));
    await userEvent.click(screen.getByRole('menuitemradio', { name: /Interrupt/ }));
    fireEvent.change(field, { target: { value: 'Adjust the approach' } });
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Interrupt with message' })).toBeEnabled(),
    );
    fireEvent.click(screen.getByRole('button', { name: 'Interrupt with message' }));
    await screen.findByText('Awaiting confirmation', { selector: '.message__delivery' });
    expect(field).toHaveValue('Adjust the approach');
    expect(h.post).not.toHaveBeenCalled();
    expect(h.client.interruptAgent).not.toHaveBeenCalled();
    const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
    expect(journal.read()).toBeNull();
    expect(journal.interruption.read()?.body).toEqual({
      turn_sequence: 1,
      expected_agent_revision: 10,
      text: 'Adjust the approach',
    });
    expect(h.control).not.toHaveBeenCalled();
    const request = h.interrupt.mock.calls[0]![1]!;
    if (reload) {
      view.unmount();
      renderWatchingCancellations(<Agent />, flashes, 'reopen');
      await screen.findByText('Awaiting confirmation', { selector: '.message__delivery' });
      expect(screen.getAllByText('Adjust the approach', { selector: 'p' })).toHaveLength(1);
    }
    expect(
      await screen.findByText('We couldn’t confirm your new message. Your draft is saved.'),
    ).toBeVisible();
    expect(
      screen.queryByText(
        /Interruption reply lost|response_control_conflict|Recover pending request/,
      ),
    ).not.toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    });
    await waitFor(() =>
      expect(h.fetch.mock.calls.map(([url]) => String(url))).toContain(
        '/api/v2/commands/cmd_interrupted_next',
      ),
    );
    await screen.findByText('Sent', { selector: '.message__delivery' });
    expect(screen.getAllByText('Adjust the approach', { selector: 'p' })).toHaveLength(1);
    expect(screen.queryByText(/Message status could not be confirmed/)).not.toBeInTheDocument();
    expect(
      screen.queryByText('Awaiting confirmation', { selector: '.message__delivery' }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue('');
    expect(h.interrupt).toHaveBeenCalledTimes(2);
    const replayed = h.interrupt.mock.calls[1]![1]!;
    expect(replayed.body).toBe(request.body);
    expect(new Headers(replayed.headers).get('idempotency-key')).toBe(
      new Headers(request.headers).get('idempotency-key'),
    );
    expect(journal.read()).toBeNull();
    expect(journal.interruption.read()?.receipt).toEqual({
      controlId: 'cmd_control',
      commandId: 'cmd_interrupted_next',
      responseId: 'resp_interrupted_next',
    });
    expect(journal.readControl()).toBeNull();
    await act(async () => {
      h.durable(
        3,
        { type: 'message', role: 'user', content: 'Adjust the approach' },
        null,
        'cmd_interrupted_next',
      );
    });
    await waitFor(() =>
      expect(
        screen.queryByText('Sent', { selector: '.message__delivery' }),
      ).not.toBeInTheDocument(),
    );
    expect(
      screen
        .getAllByRole('article', { name: 'You' })
        .filter((article) => within(article).queryByText('Adjust the approach')),
    ).toHaveLength(1);
    expect(flashes).toEqual([]);
  },
);

it.each([false, true])(
  'recovers ordinary input after an inactive-target fallback without duplicate message rows (reload: %s)',
  async (reload) => {
    const h = harness();
    h.snapshot.mockImplementation(async () =>
      json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
    );
    h.observe.mockResolvedValueOnce(json({ ...observation(), target_active: false }));
    h.post.mockRejectedValueOnce(new TypeError('Ordinary receipt lost'));
    function Agent() {
      const controller = useAgentController(h.client, 'agt_1', { viewerId: 'alice' });
      return (
        <CmaClientProvider client={h.client}>
          <AgentSurface
            agentId="agt_1"
            viewerId="alice"
            lifecycleClient={h.client}
            controller={controller}

            onNavigate={() => {}}
          />
        </CmaClientProvider>
      );
    }
    const flashes: string[] = [];
    const view = renderWatchingCancellations(<Agent />, flashes, 'live');
    await waitFor(() => expect(h.streaming).toBe(true));
    await userEvent.click(screen.getByRole('button', { name: 'Steering mode: Queue' }));
    await userEvent.click(screen.getByRole('menuitemradio', { name: /Interrupt/ }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Message' }), {
      target: { value: 'Start after the finished turn' },
    });
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Interrupt with message' })).toBeEnabled(),
    );
    fireEvent.click(screen.getByRole('button', { name: 'Interrupt with message' }));
    await screen.findByText('Awaiting confirmation', { selector: '.message__delivery' });
    expect(screen.getAllByText('Start after the finished turn', { selector: 'p' })).toHaveLength(1);
    const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
    expect(journal.interruption.read()).toBeNull();
    expect(journal.read()).toMatchObject({
      state: 'pending',
      input: 'Start after the finished turn',
    });
    expect(h.interrupt).not.toHaveBeenCalled();
    const original = h.post.mock.calls[0]![0]!;
    if (reload) {
      view.unmount();
      renderWatchingCancellations(<Agent />, flashes, 'reopen');
      await screen.findByText('Awaiting confirmation', { selector: '.message__delivery' });
      expect(screen.getAllByText('Start after the finished turn', { selector: 'p' })).toHaveLength(
        1,
      );
    }
    const recover = await screen.findByRole('button', { name: 'Recover pending request' });
    h.inputReceipt.mockImplementationOnce(async () => {
      const value = commandStatus('resp_fallback', 3);
      return json({
        ...value,
        observed_cursor: 3,
        receipt: { ...value.receipt, command_id: 'cmd_fallback', agent_order: 2 },
      });
    });
    fireEvent.click(recover);
    // The exact recovery reply already reports execution, before any event replay.
    await screen.findByText('Sent', { selector: '.message__delivery' });
    expect(
      screen.queryByText('Checking status', { selector: '.queued-input-outcomes__status' }),
    ).not.toBeInTheDocument();
    expect(screen.getAllByText('Start after the finished turn', { selector: 'p' })).toHaveLength(1);
    await act(async () => {
      h.durable(2, { type: 'turn_completed', turn_sequence: 1 });
      h.durable(
        3,
        { type: 'turn_started', turn_sequence: 3 },
        { response_id: 'resp_fallback', command_id: 'cmd_fallback', turn_sequence: 3 },
      );
      h.durable(4, { type: 'message', role: 'user', content: 'Start after the finished turn' });
    });
    expect(screen.getAllByText('Start after the finished turn', { selector: 'p' })).toHaveLength(1);
    expect(screen.queryByText('Sent', { selector: '.message__delivery' })).not.toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue('');
    expect(h.post).toHaveBeenCalledOnce();
    const replayed = h.inputReceipt.mock.lastCall![0]!;
    expect(replayed.body).toBe(original.body);
    expect(new Headers(replayed.headers).get('idempotency-key')).toBe(
      new Headers(original.headers).get('idempotency-key'),
    );
    expect(h.observe).toHaveBeenCalledOnce();
    expect(h.interrupt).not.toHaveBeenCalled();
    expect(flashes).toEqual([]);
  },
);
