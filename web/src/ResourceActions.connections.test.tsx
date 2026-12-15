import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { SandboxFundingContext } from './data/sandboxStanding';
import { deferred } from './data/testing/deferred.test-support';
import { connectionClient, type ConnectionReport } from './connections/client';
import { agentClient } from './test/agent';
import { fundingState } from './test/sandboxFunding';
import { sandboxFixture } from './test/hierarchy';
import { Actions, readyConnections } from './ResourceActions.lifecycle.fixture';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('checks resume connections silently and releases unrelated controls after acceptance', async () => {
  let finish!: (report: ConnectionReport) => void;
  const check = vi.spyOn(connectionClient, 'check').mockReturnValue(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  const reviveSandbox = vi.fn().mockResolvedValue(undefined);
  render(
    <Actions
      client={agentClient({
        reviveSandbox,
        readSandbox: async (id) => ({ ...sandboxFixture('reviving'), id }),
      })}
    />,
  );
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
  expect(check).toHaveBeenCalledWith(
    { type: 'sandbox', id: 'first' },
    undefined,
    expect.any(AbortSignal),
  );
  expect(reviveSandbox).not.toHaveBeenCalled();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  await act(async () => finish(readyConnections()));
  expect(reviveSandbox).toHaveBeenCalledOnce();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(screen.getByRole('status')).toHaveTextContent('Resume request accepted.');
  expect(screen.getByRole('button', { name: 'Resume first' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Pause second' })).toBeEnabled();
  expect(screen.queryByText('Sandbox resumed.')).not.toBeInTheDocument();
});

it('opens connection assistance only for a missing required connection', async () => {
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'owner',
    ready: false,
    checked_at: '2026-10-15T00:00:00Z',
    services: [
      {
        service: 'github',
        display_name: 'GitHub',
        kind: 'nyxid',
        state: 'missing',
        connection_mode: 'hosted',
      },
    ],
  });
  const reviveSandbox = vi.fn().mockResolvedValue(undefined);
  render(<Actions client={agentClient({ reviveSandbox })} />);
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
  expect(await screen.findByRole('dialog', { name: 'Connect your accounts' })).toBeVisible();
  expect(reviveSandbox).not.toHaveBeenCalled();
});

it.each(['unavailable', 'changed owner'] as const)(
  'keeps Resume held and exposes a failed connection check: %s',
  async (failure) => {
    const check = vi.spyOn(connectionClient, 'check');
    if (failure === 'unavailable') check.mockRejectedValue(new Error('Connections unavailable.'));
    else check.mockResolvedValue(readyConnections('another-owner'));
    const reviveSandbox = vi.fn();
    render(<Actions client={agentClient({ reviveSandbox })} />);
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
    expect(reviveSandbox).not.toHaveBeenCalled();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(
      screen
        .getAllByRole('alert')
        .some((item) =>
          item.textContent?.includes(
            failure === 'unavailable' ? 'Connections unavailable.' : 'Your CMA account changed.',
          ),
        ),
    ).toBe(true);
    expect(screen.getByRole('button', { name: 'Resume first' })).toBeEnabled();
  },
);

it('cancels a pending connection check when the viewer changes', async () => {
  let finish!: (report: ConnectionReport) => void;
  const check = vi.spyOn(connectionClient, 'check').mockReturnValue(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  const reviveSandbox = vi.fn();
  const client = agentClient({ reviveSandbox });
  const view = render(<Actions client={client} />);
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
  view.rerender(<Actions client={client} viewerId="another-owner" />);
  expect(check.mock.calls[0]![2]?.aborted).toBe(true);
  await act(async () => finish(readyConnections()));
  expect(reviveSandbox).not.toHaveBeenCalled();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
});

it('reports the latest action error and clears connection errors when another action succeeds', async () => {
  vi.spyOn(connectionClient, 'check').mockRejectedValue(new Error('Connections unavailable.'));
  const pauseSandbox = vi.fn().mockRejectedValueOnce(new Error('Pause outcome unknown.'));
  pauseSandbox.mockResolvedValueOnce(undefined);
  const reviveSandbox = vi.fn();
  render(
    <Actions
      client={agentClient({
        pauseSandbox,
        reviveSandbox,
        readSandbox: async (id) => ({ ...sandboxFixture('pausing'), id }),
      })}
    />,
  );
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  expect(screen.getByRole('status')).toHaveTextContent('We couldn’t confirm the pause request');
  expect(screen.queryByText('Pause outcome unknown.')).not.toBeInTheDocument();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
  expect(
    screen.getAllByRole('alert').some((item) => item.textContent === 'Connections unavailable.'),
  ).toBe(true);
  expect(reviveSandbox).not.toHaveBeenCalled();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  expect(screen.getByRole('alert')).toBeEmptyDOMElement();
  expect(pauseSandbox.mock.calls[1]).toEqual(pauseSandbox.mock.calls[0]);
});

it('rechecks spending after a delayed Resume connection check', async () => {
  const report = deferred<ConnectionReport>();
  vi.spyOn(connectionClient, 'check').mockReturnValue(report.promise);
  const reviveSandbox = vi.fn().mockResolvedValue(undefined);
  const client = agentClient({ reviveSandbox });
  const view = (kind: 'eligible' | 'restricted') => (
    <SandboxFundingContext value={fundingState(kind)}>
      <Actions client={client} />
    </SandboxFundingContext>
  );
  const { rerender } = render(view('eligible'));
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
  rerender(view('restricted'));
  await act(async () => report.resolve(readyConnections()));
  expect(reviveSandbox).not.toHaveBeenCalled();
});
