import { fireEvent, render, screen, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { TreePermissions } from '../shell/Tree';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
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

/** A More actions row; its accessible name also carries any unavailable reason. */
function menuItem(name: string) {
  return screen.getByRole('menuitem', { name: new RegExp(`^${name}`) });
}

it.each(['pausing', 'reviving', 'retiring'] as const)(
  'reads %s activity only once the Activity tab is opened',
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
    const tab = await screen.findByRole('tab', { name: 'Activity' });
    expect(screen.queryByRole('region', { name: 'Sandbox progress' })).not.toBeInTheDocument();
    expect(readSandboxEvents).not.toHaveBeenCalled();
    fireEvent.click(tab);
    expect(await screen.findByRole('region', { name: 'Sandbox progress' })).toBeInTheDocument();
    expect(readSandboxEvents).toHaveBeenCalled();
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
  fireEvent.click(await screen.findByRole('button', { name: 'More actions' }));
  const technical = menuItem('Technical details');
  expect(readSandboxEvents).not.toHaveBeenCalled();
  fireEvent.click(technical);
  expect(await screen.findByText('Workspace created')).toBeInTheDocument();
  expect(screen.getByText('Sandbox created')).toBeInTheDocument();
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
  fireEvent.click(await screen.findByRole('button', { name: 'More actions' }));
  fireEvent.click(menuItem('Technical details'));
  const technical = await screen.findByRole('dialog', { name: 'Technical details' });
  expect(await within(technical).findByRole('alert')).toHaveTextContent(
    'Sandbox events did not advance.',
  );
  fireEvent.click(within(technical).getByRole('button', { name: 'Close' }));
  expect(screen.getByRole('heading', { name: 'Atlas' })).toBeInTheDocument();
  expect(readSandboxEvents).toHaveBeenCalledTimes(2);
});
