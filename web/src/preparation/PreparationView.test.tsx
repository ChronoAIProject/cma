import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { AgentLifecycleOperationEvent, AgentLifecycleOperationView } from '../api/client';
import { agentMascotAssets } from '../brand/agentMascotAssets';
import { agentClient } from '../test/agent';
import { PreparationView } from './PreparationView';
import { recordPreparationObservation } from './preparationObservation';
import { derivePreparationView, type PreparationFacts } from './preparationPresentation';

function openSetupDetails() {
  const details = screen.getByText('Setup details').closest('details')!;
  details.open = true;
  fireEvent(details, new Event('toggle'));
  return details;
}

it('shows one original request and keeps recovery actions outside collapsed setup details', () => {
  const retry = vi.fn();
  const model = derivePreparationView({
    receipt: { id: 'operation' },
    canonicalTitle: 'New agent',
    readError: 'Last setup read failed',
  });
  render(
    <PreparationView
      model={model}
      message="The exact original request"
      actions={<button onClick={retry}>Retry setup status</button>}
      details={<p>Recorded provisioning stages</p>}
      notices={<p role="alert">Conversation updates interrupted</p>}
    />,
  );
  expect(screen.getAllByText('The exact original request')).toHaveLength(1);
  expect(screen.getByRole('heading', { level: 1, name: 'New agent' })).toBeVisible();
  expect(
    screen.getByRole('heading', { level: 2, name: 'Setup updates interrupted' }),
  ).toBeVisible();
  expect(screen.getByText('Setup details').closest('details')).not.toHaveAttribute('open');
  expect(screen.getByRole('status')).toHaveTextContent('Setup updates interrupted');
  expect(screen.queryByRole('list', { name: 'Task preparation steps' })).toBeNull();
  expect(screen.queryByRole('region', { name: 'Agent provisioning progress' })).toBeNull();
  expect(screen.getByText('Last setup read failed')).toBeVisible();
  expect(screen.getByText('Conversation updates interrupted')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Retry setup status' }).closest('details')).toBeNull();
  expect(retry).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Retry setup status' }));
  expect(retry).toHaveBeenCalledOnce();
});

it('does not claim acceptance or a task that has not started without evidence', () => {
  render(<PreparationView model={derivePreparationView({})} message="Unknown request" />);
  expect(screen.queryByText('Request accepted')).toBeNull();
  expect(screen.getByRole('status')).toHaveTextContent('Checking the original request');
  expect(screen.queryByText(/It hasn’t started yet/)).toBeNull();
});

it('exits the preparation surface when real task-start evidence is available', () => {
  render(
    <PreparationView
      model={derivePreparationView({ initialTask: 'started' })}
      message="Already started"
    />,
  );
  expect(screen.queryByRole('region', { name: 'Task preparation' })).toBeNull();
  expect(screen.queryByText('Already started')).toBeNull();
});

it('makes the original acceptance timestamp focusable and never turns progress into acceptance', () => {
  const model = derivePreparationView({
    receipt: { id: 'operation' },
    operation: {
      id: 'operation',
      status: 'running',
      phase: 'sandbox_allocation',
      events: [],
      accepted_at: '2026-11-23T09:00:00Z',
    },
  });
  const { container } = render(<PreparationView model={model} />);
  openSetupDetails();
  const time = container.querySelector('time')!;
  expect(time).toHaveAttribute('dateTime', '2026-11-23T09:00:00Z');
  expect(time).toHaveAttribute('tabindex', '0');
  expect(time.getAttribute('title')).toBe(time.getAttribute('aria-label'));
  expect(screen.queryByText(/Last progress/)).toBeNull();
});

/** The ring that only a running dot sends out. The row carries the same state. */
const LIVE_DOT = '[data-state="ongoing"][aria-hidden="true"] > span';
const receipt = { id: 'operation' };
const succeeded = { id: receipt.id, status: 'succeeded', phase: 'completed', events: [] };

afterEach(() => vi.useRealTimers());

it('freezes the displayed setup total when a read is interrupted and resumes on fresh evidence', async () => {
  vi.useFakeTimers({ toFake: ['Date', 'performance', 'setInterval', 'clearInterval'] });
  const acceptedAt = '2026-01-01T00:00:00Z';
  const operation: AgentLifecycleOperationView = {
    id: receipt.id,
    status: 'running',
    phase: 'sandbox_ready',
    accepted_at: acceptedAt,
    events: [
      {
        sequence: 1,
        phase: 'sandbox_ready',
        status: 'running',
        message: 'Synthetic event',
        occurred_at: '2026-01-01T00:01:46Z',
      },
    ],
  };
  const draw = (operation: AgentLifecycleOperationView, readError?: string) => (
    <PreparationView model={derivePreparationView({ receipt, operation, readError })} />
  );
  const view = render(draw(operation));
  openSetupDetails();
  await act(() => vi.advanceTimersByTimeAsync(110_000));
  expect(screen.getByText('Setup elapsed: 3m 36s')).toBeVisible();

  view.rerender(draw(operation, 'Setup status unavailable'));
  expect(screen.getByText('Setup elapsed at interruption: 3m 36s')).toBeVisible();
  await act(() => vi.advanceTimersByTimeAsync(5_000));
  expect(screen.getByText('Setup elapsed at interruption: 3m 36s')).toBeVisible();

  view.rerender(draw(structuredClone(operation)));
  expect(screen.getByText('Setup elapsed: 3m 41s')).toBeVisible();
  await act(() => vi.advanceTimersByTimeAsync(1_000));
  expect(screen.getByText('Setup elapsed: 3m 42s')).toBeVisible();
});

it('restores timing from an authorized reread after remount and isolates a different operation', async () => {
  vi.useFakeTimers({ toFake: ['Date', 'performance', 'setInterval', 'clearInterval'] });
  const client = agentClient();
  const operation: AgentLifecycleOperationView = {
    id: receipt.id,
    status: 'running',
    phase: 'sandbox_ready',
    accepted_at: '2026-01-01T00:00:00Z',
    events: [
      {
        sequence: 1,
        phase: 'sandbox_ready',
        status: 'running',
        message: 'Synthetic event',
        occurred_at: '2026-01-01T00:00:07Z',
      },
    ],
  };
  const draw = (value: AgentLifecycleOperationView) => (
    <PreparationView
      model={derivePreparationView({ receipt: { id: value.id }, operation: value })}
    />
  );
  recordPreparationObservation(operation, client, 'owner');
  const first = render(draw(operation));
  openSetupDetails();
  await act(() => vi.advanceTimersByTimeAsync(209_000));
  expect(screen.getByText('Setup elapsed: 3m 36s')).toBeVisible();
  first.unmount();

  const restored = structuredClone(operation);
  recordPreparationObservation(restored, client, 'owner');
  const second = render(draw(restored));
  openSetupDetails();
  expect(screen.getByText('Setup elapsed: 3m 36s')).toBeVisible();

  const newOperation = { ...operation, id: 'new-operation' };
  recordPreparationObservation(newOperation, client, 'owner');
  second.rerender(draw(newOperation));
  expect(screen.getByText('Setup elapsed: 7s')).toBeVisible();
  second.rerender(draw({ ...newOperation, accepted_at: undefined }));
  expect(within(openSetupDetails()).getByText('Request accepted').querySelector('time')).toBeNull();
  expect(screen.queryByText(/^Setup elapsed/)).toBeNull();
});

it.each([
  [-200, [1, 2, 3]],
  [0, [1, 2, 3]],
  [4_400, [6, 7, 4]],
  [86_400_000, [6, 7, 4]],
] as const)(
  'keeps overlapping setup times on the server timeline with a browser offset of %i ms',
  async (offset, durations) => {
    vi.useFakeTimers({ toFake: ['Date', 'performance', 'setInterval', 'clearInterval'] });
    const accepted = Date.parse('2026-01-01T00:00:00.900Z');
    vi.setSystemTime(accepted + offset);
    const event = (sequence: number, phase: string, status: string, seconds: number) => ({
      sequence,
      phase,
      status,
      message: 'Synthetic event',
      occurred_at: new Date(accepted + seconds * 1000).toISOString(),
    });
    const phases = ['sandbox_ready', 'workspace_runtime', 'key_scope_ready'];
    const steps = phases.flatMap((phase, index) => [
      event(index + 1, phase, 'running', 0),
      event(index + 4, phase, 'ready', durations[index]!),
    ]);
    // Completion order can differ from the order of the rows.
    steps.sort((a, b) => a.occurred_at.localeCompare(b.occurred_at));
    const operation: AgentLifecycleOperationView = {
      id: receipt.id,
      status: 'running',
      phase: 'agent_startup',
      accepted_at: new Date(accepted).toISOString(),
      events: [
        { ...event(8, 'agent_startup', 'running', 0), occurred_at: 'unknown' },
        ...steps.map((step, index) => ({ ...step, sequence: index + 1 })).reverse(),
        event(7, 'agent_startup', 'running', Math.max(...durations)),
      ],
    };
    const draw = (value: AgentLifecycleOperationView) => (
      <PreparationView
        model={derivePreparationView({
          receipt,
          operation: value,
          environmentReady: true,
          agentId: 'agent',
        })}
      />
    );
    const view = render(draw(operation));
    const elapsed = Math.max(...durations);
    expect(within(openSetupDetails()).getByText('Cloud computer ready')).toBeVisible();
    expect(screen.queryByRole('list', { name: 'Task preparation steps' })).toBeNull();
    expect(screen.getByRole('status')).toHaveTextContent('Starting the Agent.');
    const list = screen.getByRole('list', { name: 'Agent setup steps' });
    for (const [index, name] of ['Sandbox', 'Workspace', 'Service access'].entries()) {
      const row = within(list).getByText(name).closest('li')!;
      expect(row).toHaveTextContent(`Ready${durations[index]}s elapsed`);
    }
    const time = view.container.querySelector('time')!;
    time.focus();
    expect(screen.getByText(`Setup elapsed: ${elapsed}s`)).toBeVisible();
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    view.rerender(draw({ ...operation, events: [...operation.events, operation.events[0]!] }));
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    expect(screen.getByText(`Setup elapsed: ${elapsed + 2}s`)).toBeVisible();
    expect(time).toHaveFocus();

    view.rerender(
      draw({
        ...operation,
        status: 'succeeded',
        agent_id: 'agent',
        events: [...operation.events, event(9, 'agent_startup', 'ready', elapsed + 3)],
      }),
    );
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(screen.getByText(`Setup elapsed: ${elapsed + 3}s`)).toBeVisible();
    expect(time).toHaveFocus();
  },
);

it('uses Untitled task as the main heading while the task has no title', () => {
  render(<PreparationView model={derivePreparationView({})} message="The original request" />);
  expect(screen.getByRole('heading', { level: 1, name: 'Untitled task' })).toBeVisible();
  expect(screen.getByRole('region', { name: 'Original request' })).toHaveTextContent(
    'The original request',
  );
});

it('resumes from server progress received while hidden and keeps the focused timestamp', async () => {
  vi.useFakeTimers({ toFake: ['Date', 'performance', 'setInterval', 'clearInterval'] });
  const acceptedAt = '2026-01-01T00:00:00Z';
  const progress = (sequence: number, seconds: number): AgentLifecycleOperationEvent => ({
    sequence,
    phase: 'agent_startup',
    status: 'running',
    message: 'Synthetic event',
    occurred_at: new Date(Date.parse(acceptedAt) + seconds * 1000).toISOString(),
  });
  const operation: AgentLifecycleOperationView = {
    id: receipt.id,
    status: 'waiting_for_connection',
    phase: 'agent_startup',
    accepted_at: acceptedAt,
    events: [progress(1, 4)],
  };
  const draw = (value: AgentLifecycleOperationView) => (
    <PreparationView
      model={derivePreparationView({ receipt, operation: value, environmentReady: true })}
    />
  );
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  const client = agentClient();
  try {
    recordPreparationObservation(operation, client, 'owner');
    const view = render(draw(operation));
    openSetupDetails();
    expect(screen.getByRole('status')).toHaveTextContent('Waiting for connection');
    const time = view.container.querySelector('time')!;
    time.focus();
    hidden.mockReturnValue(true);
    fireEvent(document, new Event('visibilitychange'));
    await act(() => vi.advanceTimersByTimeAsync(3_000));
    expect(screen.getByText('Setup elapsed: 4s')).toBeVisible();
    const updated = {
      ...operation,
      status: 'running',
      phase: 'recoverable_pending',
      events: [progress(1, 4), progress(2, 9)],
    };
    recordPreparationObservation(updated, client, 'owner');
    view.rerender(draw(updated));
    expect(screen.getByRole('status')).toHaveTextContent('Setup is taking longer than expected');
    await act(() => vi.advanceTimersByTimeAsync(2_000));
    vi.setSystemTime(0);
    hidden.mockReturnValue(false);
    fireEvent(document, new Event('visibilitychange'));
    fireEvent.focus(window);
    expect(screen.getByText('Setup elapsed: 11s')).toBeVisible();
    expect(time).toHaveFocus();
    const delayed = { ...updated, events: [...updated.events, progress(3, 10)] };
    recordPreparationObservation(delayed, client, 'owner');
    view.rerender(draw(delayed));
    expect(screen.getByText('Setup elapsed: 11s')).toBeVisible();
    const repeated = { ...delayed, events: delayed.events.map((event) => ({ ...event })) };
    recordPreparationObservation(repeated, client, 'owner');
    view.unmount();
    render(draw(repeated));
    openSetupDetails();
    expect(screen.getByText('Setup elapsed: 11s')).toBeVisible();
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    expect(screen.getByText('Setup elapsed: 12s')).toBeVisible();
  } finally {
    hidden.mockRestore();
  }
});

it('does not report a reversed step duration or accept success for another Agent as ready', () => {
  const operation: AgentLifecycleOperationView = {
    id: receipt.id,
    status: 'succeeded',
    phase: 'completed',
    agent_id: 'other-agent',
    accepted_at: '2026-01-01T00:00:00Z',
    events: [
      {
        sequence: 1,
        phase: 'sandbox_ready',
        status: 'running',
        message: '',
        occurred_at: '2026-01-01T00:00:05Z',
      },
      {
        sequence: 2,
        phase: 'sandbox_ready',
        status: 'ready',
        message: '',
        occurred_at: '2026-01-01T00:00:04Z',
      },
    ],
  };
  render(
    <PreparationView model={derivePreparationView({ receipt, operation, agentId: 'agent' })} />,
  );
  expect(screen.getByRole('heading', { name: 'Preparing your Agent' })).toBeVisible();
  openSetupDetails();
  const sandbox = screen.getByText('Sandbox', { exact: true }).closest('li')!;
  expect(within(sandbox).getByText('Ready')).toBeVisible();
  expect(within(sandbox).queryByText(/elapsed/)).toBeNull();
  expect(screen.getByText('Setup elapsed: 5s')).toBeVisible();
});

it('withholds setup elapsed when the operation has no usable acceptance time', () => {
  const model = derivePreparationView({
    receipt,
    operation: {
      id: receipt.id,
      status: 'running',
      phase: 'sandbox_ready',
      accepted_at: 'unknown',
      events: [],
    },
  });
  render(<PreparationView model={model} />);
  expect(openSetupDetails().querySelector('time[dateTime]')).toBeNull();
  expect(screen.queryByText(/^Setup elapsed/)).toBeNull();
});

it.each([false, true])('shows live setup immediately with a shared desktop=%s', async (desktop) => {
  vi.useFakeTimers({ toFake: ['Date', 'performance', 'setInterval', 'clearInterval'] });
  const accepted = Date.now() - 5_000;
  const event = (
    sequence: number,
    phase: string,
    status: string,
    seconds: number,
  ): AgentLifecycleOperationEvent => ({
    sequence,
    phase,
    status,
    message: 'Synthetic event',
    occurred_at: new Date(accepted + seconds * 1_000).toISOString(),
  });
  const operation: AgentLifecycleOperationView = {
    id: receipt.id,
    status: 'running',
    phase: 'key_scope_ready',
    accepted_at: new Date(accepted).toISOString(),
    events: [
      event(1, 'sandbox_ready', 'running', 1),
      event(2, 'sandbox_ready', 'ready', 2),
      event(3, 'key_scope_ready', 'running', 2),
    ],
  };
  const draw = (value: AgentLifecycleOperationView, extra: PreparationFacts = {}) => (
    <PreparationView model={derivePreparationView({ receipt, operation: value, ...extra })} />
  );
  const view = render(draw(operation));
  openSetupDetails();
  const list = screen.getByRole('list', { name: 'Agent setup steps' });
  const row = (label: string) => within(list).getByText(label).closest('li')!;
  expect(within(row('Sandbox')).getByText('Ready')).toBeVisible();
  expect(within(row('Workspace')).getByText('Waiting')).toBeVisible();
  expect(row('Service access')).toHaveAttribute('aria-current', 'step');
  expect(row('Service access').querySelector(LIVE_DOT)).toBeInTheDocument();
  expect(within(row('Agent startup')).getByText('Waiting')).toBeVisible();
  expect(screen.getByText('Setup elapsed: 2s')).toBeVisible();
  expect(screen.getByRole('status')).toHaveTextContent('Setting up service access.');
  await act(() => vi.advanceTimersByTimeAsync(1_000));
  expect(screen.getByText('Setup elapsed: 3s')).toBeVisible();
  expect(screen.getByRole('status')).toHaveTextContent('Setting up service access.');

  const phase = desktop ? 'desktop_preparation' : 'workspace_runtime';
  const label = desktop ? 'Desktop preparation' : 'Workspace';
  const activity = desktop ? 'preparing the shared desktop' : 'preparing the workspace';
  const running = {
    ...operation,
    phase,
    events: [
      ...operation.events,
      event(4, 'key_scope_ready', 'ready', 6),
      event(5, phase, 'running', 6),
    ],
  };
  view.rerender(draw(running));
  expect(within(row('Service access')).getByText('Ready')).toBeVisible();
  expect(row(label)).toHaveAttribute('aria-current', 'step');
  expect(list.querySelectorAll(LIVE_DOT)).toHaveLength(1);
  await act(() => vi.advanceTimersByTimeAsync(15_000));
  expect(screen.getByRole('status')).toHaveTextContent(`Still ${activity}.`);
  expect(screen.queryByText('Retrying')).toBeNull();
  view.rerender(draw({ ...running, status: 'queued' }));
  expect(within(row(label)).getByText('Retrying')).toBeVisible();

  view.rerender(draw(running, { readError: 'The last update could not be read.' }));
  expect(screen.getByRole('status')).toHaveTextContent('Checking setup updates');
  expect(list.querySelector(LIVE_DOT)).toBeNull();
  expect(within(row(label)).getByText('In progress')).toBeVisible();
  expect(screen.getByText('Setup elapsed at interruption: 21s')).toBeVisible();
  act(() => {
    vi.setSystemTime(accepted + 25_000);
    fireEvent.focus(window);
  });
  expect(screen.getByText('Setup elapsed at interruption: 21s')).toBeVisible();

  view.rerender(draw({ ...running, status: 'failed', phase: 'failed' }));
  expect(screen.getByText('Setup elapsed at last update: 6s')).toBeVisible();

  view.rerender(
    draw({
      ...running,
      status: 'failed',
      events: [...running.events, event(6, phase, 'failed', 25)],
    }),
  );
  expect(within(row(label)).getByText('Failed')).toBeVisible();
  expect(screen.getByRole('alert')).toHaveTextContent('Review the setup before trying again.');
  await act(() => vi.advanceTimersByTimeAsync(3_000));
  expect(screen.getByText('Setup elapsed: 25s')).toBeVisible();
  expect(vi.getTimerCount()).toBe(0);
});

it.each([
  ['preparing', { receipt }, 'Getting its cloud computer ready'],
  ['question', { connectionRequired: true }, 'Waiting for connection'],
  ['rest', { receipt, readError: 'Read interrupted' }, 'Setup updates interrupted'],
  ['failed', { receipt, setupFailure: 'Confirmed failure' }, 'Setup needs attention'],
  ['rest', { receipt, environmentReady: true }, 'Cloud computer ready'],
  ['preparing', { receipt, operation: succeeded }, 'Preparing your Agent'],
  [
    'ready',
    { receipt, operation: { ...succeeded, agent_id: 'agent' }, agentId: 'agent' },
    'Cloud computer ready',
  ],
  [
    'preparing',
    { receipt, operation: { ...succeeded, agent_id: 'old-agent' }, agentId: 'agent' },
    'Preparing your Agent',
  ],
] as const)(
  'uses one decorative %s poster with the existing setup text',
  (action, facts, title) => {
    const model = derivePreparationView(facts satisfies PreparationFacts);
    render(<PreparationView model={model} />);
    const poster = screen.getByTestId('agent-mascot').querySelector('img');
    expect(screen.getByRole('heading', { name: title })).toBeVisible();
    expect(poster).toHaveAttribute('src', agentMascotAssets[action].light.posters[48]);
    expect(poster?.closest('[aria-hidden="true"]')).not.toBeNull();
    expect(screen.queryByRole('progressbar')).toBeNull();
  },
);
