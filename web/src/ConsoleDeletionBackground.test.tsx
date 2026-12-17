import { ToastRegion } from './ui/ToastRegion';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from './api/context';
import type { User } from './auth/types';
import { Console } from './Console';
import { agentClient } from './test/agent';
import { sandboxFixture } from './test/hierarchy';
import { renderWithQueryClient as render } from './test/query';
import { persistDeletion, restoreDeletions } from './deletionRecovery';

it('keeps accepted cleanup optional across navigation and allows deleting another Sandbox', async () => {
  const actor = userEvent.setup();
  const user: User = {
    id: 'owner',
    handle: 'Owner',
    visitor: false,
    capabilities: ['create_sandbox', 'use_own_sandboxes', 'delete_own_sandbox'],
  };
  const sandboxes = ['first', 'second'].map((id) => ({
    ...sandboxFixture(),
    id,
    name: id,
    workspaces: [],
    workspaceCount: 0,
    worktreeCount: 0,
    agentCount: 0,
  }));
  const deleteSandbox = vi.fn().mockResolvedValue(undefined);
  const client = agentClient({
    deleteSandbox,
    listSandboxes: async () => ({ items: sandboxes }),
    readSandbox: async (id) => sandboxes.find((sandbox) => sandbox.id === id)!,
  });
  const draw = (id: string) => (
    <CmaClientProvider client={client}>
      <Console
        user={user}
        route={{ kind: 'sandbox', sandboxId: id }}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
      <ToastRegion />
    </CmaClientProvider>
  );
  const view = render(draw('first'));
  const remove = async () => {
    await actor.click(await screen.findByRole('button', { name: 'More actions' }));
    await actor.click(screen.getByRole('menuitem', { name: 'Delete Sandbox' }));
    await actor.click(
      await screen.findByRole('checkbox', {
        name: 'I understand this Sandbox will be deleted.',
      }),
    );
    await actor.click(screen.getByRole('button', { name: 'Request deletion' }));
  };
  await remove();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(screen.queryByRole('treeitem', { name: /first/ })).not.toBeInTheDocument();
  expect(screen.getByText('1 deletion needs checking')).toBeInTheDocument();
  view.rerender(draw('second'));
  await act(async () => {});
  expect(screen.getByRole('button', { name: 'Pause' })).toBeEnabled();
  await remove();
  expect(deleteSandbox.mock.calls.map(([id]) => id)).toEqual(['first', 'second']);
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(screen.getByText('2 deletions need checking')).toBeInTheDocument();
  expect(screen.getByRole('list', { name: 'Current notifications' })).toHaveTextContent(
    '2 environment deletions unverified',
  );
  view.unmount();
  render(draw('second'));
  await act(async () => {});
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  await actor.click(screen.getByRole('button', { name: 'Deletion status' }));
  const progress = screen.getByRole('dialog', { name: 'Deletion progress' });
  await actor.click(
    within(progress).getByRole('button', { name: 'View deletion status for Sandbox 2' }),
  );
  expect(screen.getByRole('dialog', { name: 'Sandbox deletion status' })).toBeInTheDocument();
  expect(deleteSandbox).toHaveBeenCalledTimes(2);
});

it.each([
  { name: 'while away despite list omission', returns: false, openProgress: false },
  { name: 'on re-entry', returns: true, openProgress: false },
  { name: 'with progress open and a stale list', returns: false, openProgress: true },
])('reconciles an accepted notice $name', async ({ returns, openProgress }) => {
  const request = {
    action: { kind: 'delete_sandbox' as const, sandboxId: 'sbx_1' },
    key: 'synthetic-background-request',
    accepted: true,
  };
  persistDeletion('owner', request);
  const readSandbox = vi.fn().mockResolvedValue(sandboxFixture('retiring'));
  const listSandboxes = vi.fn().mockResolvedValue({
    items: openProgress ? [sandboxFixture('retiring')] : [],
  });
  const client = agentClient({ readSandbox, listSandboxes });
  const draw = (home: boolean) => (
    <CmaClientProvider client={client}>
      <Console
        user={{
          id: 'owner',
          handle: 'Owner',
          visitor: false,
          capabilities: ['use_own_sandboxes'],
        }}
        route={home ? { kind: 'home' } : { kind: 'sandbox', sandboxId: 'sbx_1' }}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
      <ToastRegion />
    </CmaClientProvider>
  );
  const view = render(draw(false));
  await waitFor(() =>
    expect(screen.getByRole('list', { name: 'Current notifications' })).toHaveTextContent(
      openProgress ? 'Deleting 1 environment' : '1 environment deletion unverified',
    ),
  );
  view.rerender(draw(true));
  await act(async () => {});
  expect(restoreDeletions('owner')).toEqual([request]);
  const label = openProgress ? 'Cleaning up 1 sandbox' : '1 deletion needs checking';
  expect(screen.getByText(label)).toBeInTheDocument();
  if (openProgress) {
    const opener = screen.getByRole('button', { name: 'Deletion status' });
    opener.focus();
    fireEvent.click(opener);
    expect(screen.getByRole('dialog', { name: 'Deletion progress' })).toBeVisible();
  }
  const listReads = listSandboxes.mock.calls.length;
  readSandbox.mockResolvedValue(sandboxFixture('retired'));
  if (returns) view.rerender(draw(false));
  await waitFor(
    () => {
      expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
      expect(screen.queryByText(label)).not.toBeInTheDocument();
      expect(screen.queryByRole('dialog', { name: 'Deletion progress' })).not.toBeInTheDocument();
      expect(restoreDeletions('owner')).toEqual([]);
      expect(listSandboxes.mock.calls.length).toBeGreaterThan(listReads);
      if (openProgress) expect(screen.getByRole('main')).toHaveFocus();
    },
    { timeout: 3200 },
  );
});
