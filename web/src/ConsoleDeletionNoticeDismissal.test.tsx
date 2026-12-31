import { ToastRegion } from './ui/ToastRegion';
import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from './api/context';
import { Console } from './Console';
import { persistDeletion, restoreDeletions } from './deletionRecovery';
import type { AppRoute } from './routing/routes';
import { agentClient } from './test/agent';
import { sandboxFixture } from './test/hierarchy';

it.each([
  { status: 'retired', title: 'Sandbox deleted', dismiss: 'Done', remaining: true },
  { status: 'retired', title: 'Sandbox deleted', dismiss: 'Done', remaining: false },
  { status: 'retiring', title: 'Sandbox deletion stopped', dismiss: 'Close', remaining: true },
  { status: 'retiring', title: 'Sandbox deletion stopped', dismiss: 'Close', remaining: false },
] as const)('keeps status and focus for $title (mixed: $remaining)', async (receipt) => {
  const actor = userEvent.setup();
  const sandbox = sandboxFixture(receipt.status);
  const viewer = `receipt-${receipt.dismiss}-${receipt.remaining}`;
  for (const sandboxId of receipt.remaining ? [sandbox.id, 'sbx_other'] : [sandbox.id]) {
    persistDeletion(viewer, {
      key: `receipt-${sandboxId}`,
      accepted: true,
      action: { kind: 'delete_sandbox', sandboxId },
    });
  }
  const client = agentClient({
    readSandbox: async (id) =>
      id !== sandbox.id
        ? { ...sandbox, id, status: 'retiring' }
        : receipt.status === 'retiring'
          ? {
              ...sandbox,
              lifecycle: {
                pause: { allowed: false },
                revive: { allowed: false },
                result: {
                  state: 'failed',
                  code: 'retirement_retry_exhausted',
                  continuing: false,
                  actions: ['observe'],
                },
              },
            }
          : sandbox,
    listSandboxes: async () => ({ items: [] }),
  });
  render(
    <CmaClientProvider client={client}>
      <Console
        user={{
          id: viewer,
          handle: 'Owner',
          visitor: false,
          capabilities: ['use_own_sandboxes'],
        }}
        route={{ kind: 'home' }}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
      <ToastRegion />
    </CmaClientProvider>,
  );
  const openProgress = () => screen.getByRole('button', { name: 'View deletion receipts' });
  await actor.click(openProgress());
  const progress = screen.getByRole('dialog', { name: 'Deletion progress' });
  await actor.click(
    within(progress).getByRole('button', { name: 'View deletion status for Sandbox 1' }),
  );
  const dialog = await screen.findByRole('dialog', { name: receipt.title });
  const dismiss = within(dialog).getByText(receipt.dismiss, { selector: 'button' });
  dismiss.focus();
  await actor.keyboard('{Enter}');
  const stopped = receipt.status === 'retiring';
  await waitFor(() =>
    expect(stopped || receipt.remaining ? openProgress() : screen.getByRole('main')).toHaveFocus(),
  );
  if (!stopped) return;

  await actor.click(screen.getByRole('button', { name: 'Environments' }));
  const notice = screen.getByRole('list', { name: 'Current notifications' });
  expect(notice).toHaveTextContent(
    receipt.remaining
      ? '1 environment deletion unverified · 1 deletion needs attention'
      : '1 deletion needs attention',
  );
  await actor.click(within(notice).getByRole('button', { name: 'Deletion status' }));
  const reopened = screen.getByRole('dialog', { name: 'Deletion progress' });
  const row = within(reopened).getByText('Sandbox deletion stopped.').closest('li')!;
  expect(row).toHaveTextContent('Sandbox deletion stopped.');
  await actor.click(within(row).getByRole('button'));
  expect(await screen.findByRole('dialog', { name: receipt.title })).toBeVisible();
});

it('remembers dismissal across navigation and reload while all progress remains reachable', async () => {
  await import('./sandbox/SandboxPage');
  const actor = userEvent.setup();
  const requests = [
    {
      key: 'environment-request',
      accepted: true,
      action: { kind: 'delete_sandbox' as const, sandboxId: 'sbx_1' },
    },
    {
      key: 'agent-request',
      accepted: true,
      action: { kind: 'delete_agent' as const, agentId: 'agt_1' },
    },
    {
      key: 'workspace-request',
      accepted: true,
      action: { kind: 'remove_workspace' as const, workspaceId: 'ws_1' },
    },
  ];
  requests.forEach((request) => persistDeletion('owner', request));
  const deleteSandbox = vi.fn();
  const readSandbox = vi.fn().mockResolvedValue(sandboxFixture('retiring'));
  const client = agentClient({
    deleteSandbox,
    readSandbox,
    listSandboxes: async () => ({ items: [] }),
  });
  const draw = (route: AppRoute, viewer = 'owner') => (
    <CmaClientProvider client={client}>
      <Console
        user={{ id: viewer, handle: viewer, visitor: false, capabilities: ['use_own_sandboxes'] }}
        route={route}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
      <ToastRegion />
    </CmaClientProvider>
  );
  const environment: AppRoute = { kind: 'sandbox', sandboxId: 'sbx_1' };
  const view = render(draw(environment));
  await actor.click(await screen.findByRole('button', { name: 'Dismiss notification' }));
  expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
  view.rerender(draw({ kind: 'home' }));
  await act(async () => {});
  expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
  view.unmount();
  const reloaded = render(draw(environment));
  await act(async () => {});
  expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
  await actor.click(screen.getByRole('button', { name: 'View deletion receipts' }));
  const progress = screen.getByRole('dialog', { name: 'Deletion progress' });
  expect(within(progress).getAllByRole('listitem')).toHaveLength(3);
  expect(restoreDeletions('owner')).toEqual(expect.arrayContaining(requests));
  expect(deleteSandbox).not.toHaveBeenCalled();
  await actor.keyboard('{Escape}');
  readSandbox.mockResolvedValue(sandboxFixture('retired'));
  await act(async () => reloaded.rerender(draw({ kind: 'home' })));
  await act(async () => reloaded.rerender(draw(environment)));
  await waitFor(() => expect(restoreDeletions('owner')).toHaveLength(2));
  expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
  expect(restoreDeletions('owner')).toEqual(expect.arrayContaining(requests.slice(1)));
});

it('keeps restored notices in the single overlay across navigation', async () => {
  const actor = userEvent.setup();
  persistDeletion('owner', {
    key: 'old-request',
    accepted: true,
    action: { kind: 'delete_agent', agentId: 'agt_1' },
  });
  const client = agentClient({ listSandboxes: async () => ({ items: [] }) });
  render(
    <CmaClientProvider client={client}>
      <Console
        user={{ id: 'owner', handle: 'Owner', visitor: false, capabilities: ['use_own_sandboxes'] }}
        route={{ kind: 'home' }}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
      <ToastRegion />
    </CmaClientProvider>,
  );
  await act(async () => {});
  expect(screen.getByRole('list', { name: 'Current notifications' })).toBeVisible();
  await actor.click(screen.getByRole('button', { name: 'Environments' }));
  const notice = screen.getByRole('list', { name: 'Current notifications' });
  expect(notice.closest('main')).toBeNull();
  await actor.click(within(notice).getByRole('button', { name: 'Dismiss notification' }));
  expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
  expect(restoreDeletions('owner')).toHaveLength(1);
});
