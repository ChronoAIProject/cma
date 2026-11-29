import '../../test/connectedAccounts';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { AgentSurface } from '../AgentSurface';
import { useAgentController } from '../controller';
import { CmaClientProvider } from '../../api/context';
import { binding, harness, item, json, page } from './controller.fixture';
import { commandStatus, observation } from './controls.fixture';

afterEach(() => vi.useRealTimers());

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
      .mockImplementationOnce(async () =>
        json({
          ...commandStatus(null, turn),
          status: 'queued',
          turn_sequence: null,
          delivery: null,
          observed_cursor: null,
        }),
      )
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
            detailsOpen={false}
            onDetailsOpenChange={vi.fn()}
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
    expect(subscriptions()).toHaveLength(1);
    expect(h.cancel).not.toHaveBeenCalled();
    await act(() => vi.advanceTimersByTimeAsync(1000));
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
