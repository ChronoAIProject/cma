import { ApiError } from '@cma/client';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import type { CmaWebClient } from '../api/client';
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

it('opens the earliest event after the recent 100-event window and pages forward and back', async () => {
  const events = Array.from({ length: 201 }, (_, index) => ({
    sandboxId: 'sbx_1',
    seq: (index + 1) * 2,
    appendedAt: '2026-09-06T00:00:00Z',
    kind: { type: index === 0 ? 'workspace_created' : index === 200 ? 'rotated' : 'created' },
  }));
  const readSandboxEvents = vi.fn<CmaWebClient['readSandboxEvents']>(async (_id, options) =>
    events.filter(({ seq }) => seq > (options?.cursor ?? 0)).slice(0, 200),
  );
  const user = userEvent.setup();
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
  await user.click(progress);
  const recent = within(await screen.findByRole('region', { name: 'Recorded activity' }));
  expect(await recent.findByText('Environment updated')).toBeVisible();
  expect(recent.getAllByRole('listitem')).toHaveLength(100);
  expect(recent.queryByText('Workspace added')).not.toBeInTheDocument();
  expect(readSandboxEvents.mock.calls.map(([, options]) => options?.cursor)).toEqual([0, 400, 402]);

  await user.click(screen.getByText('Browse full activity history'));
  const first = within(await screen.findByRole('region', { name: 'History events' }));
  expect(first.getByText('Workspace added')).toBeVisible();
  expect(first.getAllByRole('listitem')).toHaveLength(200);
  const later = screen.getByRole('button', { name: 'Later page' });
  await user.click(later);
  await waitFor(() => expect(screen.getByText('Activity history page 2.')).toBeVisible());
  expect(later).toHaveFocus();
  expect(
    within(screen.getByRole('region', { name: 'History events' })).getByText('Environment updated'),
  ).toBeVisible();
  await user.click(later);
  expect(await screen.findByText('End of activity history.')).toBeVisible();
  expect(later).toHaveAttribute('aria-disabled', 'true');
  await user.click(screen.getByRole('button', { name: 'Earlier page' }));
  await screen.findByText('Activity history page 2.');
  await user.click(screen.getByRole('button', { name: 'Earlier page' }));
  expect(
    await within(await screen.findByRole('region', { name: 'History events' })).findByText(
      'Workspace added',
    ),
  ).toBeVisible();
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

it('clears the recent activity after a history page reports loss of access', async () => {
  let denied = false;
  const readSandboxEvents: CmaWebClient['readSandboxEvents'] = async (_id, options) => {
    if (denied) throw new ApiError(403, 'Access denied');
    return options?.cursor
      ? []
      : [
          {
            sandboxId: 'sbx_1',
            seq: 1,
            appendedAt: '2026-09-06T00:00:00Z',
            kind: { type: 'created' },
          },
        ];
  };
  const user = userEvent.setup();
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
  await user.click(await screen.findByText('Progress and history'));
  expect(await screen.findByText('Environment created')).toBeVisible();

  denied = true;
  const browse = screen.getByText('Browse full activity history');
  await user.click(browse);
  expect(await screen.findByText('Activity history is unavailable.')).toBeVisible();
  await waitFor(() => expect(screen.queryByText('Environment created')).not.toBeInTheDocument());
  expect(screen.queryByRole('region', { name: 'History events' })).not.toBeInTheDocument();
  expect(browse).toHaveFocus();
});
