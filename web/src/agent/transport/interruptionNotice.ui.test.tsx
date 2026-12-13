import { Profiler } from 'react';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../../api/context';
import { connectionClient } from '../../connections/client';
import { accessRequests } from '../accessRequests';
import { AgentSurface } from '../AgentSurface';
import { useAgentController } from '../controller';
import { binding, harness, item, json, page } from './controller.fixture';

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
    // Inspect each committed DOM, including one replaced before a waitFor assertion could run.
    const mount = (phase: 'live' | 'replay') =>
      render(
        <Profiler
          id="conversation"
          onRender={() => {
            for (const notice of screen.queryAllByText(/\bcancell?ed\b/i)) {
              flashes.push(phase + ': ' + notice.textContent);
            }
          }}
        >
          <Agent />
        </Profiler>,
      );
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
