import { fireEvent, render, screen, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { TreePermissions } from '../shell/Tree';
import { agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { SandboxPage } from './SandboxPage';

const permissions: TreePermissions = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: true,
  deleteSandbox: true,
  removeWorkspace: true,
  stopAgent: true,
  deleteAgent: true,
  exportHistory: true,
};

it.each(['active', 'paused'] as const)(
  'identifies simultaneous Agent transitions in a %s Sandbox',
  async (status) => {
    const workspace = workspaceFixture();
    const first = workspace.agents[0]!;
    const agents = [first, { ...first, id: 'agt_2', title: 'Agent two' }];
    const readSandboxEvents = vi
      .fn()
      .mockResolvedValueOnce(
        ['agt_1', 'agt_2', 'agt_retained'].map((agent_id, index) => ({
          sandboxId: 'sbx_1',
          seq: index + 1,
          appendedAt: '2026-09-06T00:01:00Z',
          kind: { type: 'agent_status_changed', agent_id, from: 'ready', to: 'paused' },
        })),
      )
      .mockResolvedValue([]);
    render(
      <SandboxPage
        client={agentClient({
          readSandbox: async () => sandboxFixture(status),
          readWorkspace: async () => ({ ...workspace, agents }),
          readSandboxEvents,
        })}
        sandboxId="sbx_1"
        revision={0}
        permissions={permissions}
        busy={false}
        onAction={vi.fn()}
        onNavigate={vi.fn()}
      />,
    );

    if (status === 'active') fireEvent.click(await screen.findByText('Progress and history'));
    const rows = within(await screen.findByRole('region', { name: 'Recorded activity' }));
    expect(await rows.findByText('Agent one (agt_1): Paused')).toBeVisible();
    expect(rows.getByText('Agent two (agt_2): Paused')).toBeVisible();
    expect(rows.getByText('Agent agt_retained: Paused')).toBeVisible();
  },
);

it.each(['pausing', 'reviving', 'retiring'] as const)(
  'reads %s activity in Overview and keeps a single observer on Machine',
  async (status) => {
    const readSandboxEvents = vi.fn(async () => []);
    render(
      <SandboxPage
        client={agentClient({ readSandbox: async () => sandboxFixture(status), readSandboxEvents })}
        sandboxId="sbx_1"
        revision={0}
        permissions={permissions}
        busy={false}
        onAction={vi.fn()}
        onNavigate={vi.fn()}
      />,
    );
    expect(await screen.findByRole('region', { name: 'Sandbox progress' })).toBeVisible();
    expect(readSandboxEvents).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole('tab', { name: 'Machine' }));
    expect(readSandboxEvents).toHaveBeenCalledTimes(1);
  },
);

it('pages the complete Sandbox event timeline before displaying it', async () => {
  const readSandboxEvents = vi
    .fn()
    .mockResolvedValueOnce([
      { sandboxId: 'sbx_1', seq: 1, appendedAt: '2026-09-06T00:00:00Z', kind: { type: 'created' } },
    ])
    .mockResolvedValueOnce([
      {
        sandboxId: 'sbx_1',
        seq: 2,
        appendedAt: '2026-09-06T00:01:00Z',
        kind: { type: 'workspace_created' },
      },
    ])
    .mockResolvedValueOnce([]);
  render(
    <SandboxPage
      client={agentClient({ readSandboxEvents })}
      sandboxId="sbx_1"
      revision={0}
      permissions={permissions}
      busy={false}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );
  const progress = await screen.findByText('Progress and history');
  expect(readSandboxEvents).not.toHaveBeenCalled();
  fireEvent.click(progress);
  expect(await screen.findByText('Workspace added')).toBeInTheDocument();
  expect(screen.getByText('Environment created')).toBeInTheDocument();
  expect(readSandboxEvents.mock.calls.map((call) => call[1].cursor)).toEqual([0, 1, 2]);
});

it('fails closed for a nonadvancing Sandbox event page', async () => {
  const readSandboxEvents = vi
    .fn()
    .mockResolvedValue([
      { sandboxId: 'sbx_1', seq: 1, appendedAt: '2026-09-06T00:00:00Z', kind: { type: 'created' } },
    ]);
  render(
    <SandboxPage
      client={agentClient({ readSandboxEvents })}
      sandboxId="sbx_1"
      revision={0}
      permissions={permissions}
      busy={false}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );
  const progress = await screen.findByText('Progress and history');
  fireEvent.click(progress);
  expect(await screen.findByText('Activity updates interrupted. Reconnecting.')).toBeVisible();
  fireEvent.click(progress);
  expect(screen.getByRole('heading', { name: 'Atlas' })).toBeInTheDocument();
  expect(readSandboxEvents).toHaveBeenCalledTimes(2);
});
