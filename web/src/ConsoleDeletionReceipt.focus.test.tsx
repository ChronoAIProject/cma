import { ToastRegion } from './ui/ToastRegion';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from './api/context';
import { Console } from './Console';
import { persistDeletion } from './deletionRecovery';
import { agentClient } from './test/agent';
import { sandboxFixture } from './test/hierarchy';

function setup({ remaining = true, stopped = false } = {}) {
  const sandbox = sandboxFixture('retiring');
  const readSandbox = vi.fn().mockResolvedValue(sandbox);
  if (stopped)
    readSandbox.mockResolvedValue({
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
    });
  for (const sandboxId of remaining ? [sandbox.id, 'sbx_other'] : [sandbox.id])
    persistDeletion('receipt-owner', {
      key: `receipt-${sandboxId}`,
      accepted: true,
      action: { kind: 'delete_sandbox', sandboxId },
    });
  const client = agentClient({
    readSandbox: (id) =>
      id === sandbox.id
        ? readSandbox()
        : Promise.resolve({ ...sandbox, id, name: 'Other environment' }),
    listSandboxes: async () => ({ items: [] }),
  });
  render(
    <CmaClientProvider client={client}>
      <Console
        user={{
          id: 'receipt-owner',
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
  return {
    actor: userEvent.setup(),
    complete: async () => {
      readSandbox.mockResolvedValue({ ...sandbox, status: 'retired' });
      await act(async () => fireEvent(document, new Event('visibilitychange')));
      return screen.findByRole('dialog', { name: 'Sandbox deleted' });
    },
  };
}

async function openSidebarReceipt(actor: ReturnType<typeof userEvent.setup>, count = 2) {
  await actor.click(
    await screen.findByText(
      count === 1 ? '1 deletion needs checking' : '2 deletions need checking',
    ),
  );
  const progress = screen.getByRole('list', { name: 'Sandbox deletion progress' });
  const opener = within(progress).getAllByRole('button', { name: /^View status for/ })[0]!;
  await actor.click(opener);
  return opener;
}

async function openReceipt(
  actor: ReturnType<typeof userEvent.setup>,
  source: 'sidebar' | 'status button',
  count = 2,
) {
  if (source === 'sidebar') return openSidebarReceipt(actor, count);
  await actor.click(screen.getByRole('button', { name: 'View deletion receipts' }));
  const progress = screen.getByRole('dialog', { name: 'Deletion progress' });
  const opener = within(progress).getByRole('button', {
    name: 'View deletion status for Sandbox 1',
  });
  await actor.click(opener);
  return opener;
}

it.each(
  (['sidebar', 'status button'] as const).flatMap((source) =>
    (['header Close', 'footer Done', 'Escape'] as const).map((dismiss) => ({ source, dismiss })),
  ),
)(
  'returns to persistent deletion status after $dismiss dismisses a completed receipt from $source',
  async ({ source, dismiss }) => {
    const { actor, complete } = setup();
    const fallback = screen.getByRole('button', { name: 'View deletion receipts' });
    const opener = await openReceipt(actor, source);
    const dialog = await complete();
    expect(opener).not.toBeInTheDocument();
    if (dismiss === 'Escape') await actor.keyboard('{Escape}');
    else
      await actor.click(
        within(dialog).getByRole('button', {
          name: dismiss === 'header Close' ? 'Close' : 'Done',
        }),
      );
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    await waitFor(() => expect(fallback).toHaveFocus());
    expect(document.body).not.toHaveFocus();
  },
);

it.each(['sidebar', 'status button'] as const)(
  'returns to the main landmark when the completed receipt from %s and status button both disappear',
  async (source) => {
    const { actor, complete } = setup({ remaining: false });
    const fallback = screen.getByRole('main');
    const status = screen.getByRole('button', { name: 'View deletion receipts' });
    const opener = await openReceipt(actor, source, 1);
    const dialog = await complete();
    expect(opener).not.toBeInTheDocument();
    expect(status).not.toBeInTheDocument();
    await actor.click(within(dialog).getByRole('button', { name: 'Done' }));
    await waitFor(() => expect(fallback).toHaveFocus());
    expect(document.body).not.toHaveFocus();
  },
);

it.each(['available', 'removed', 'disabled', 'hidden'] as const)(
  'returns focus after footer Close on a stopped receipt with an %s opener',
  async (availability) => {
    const { actor } = setup({ stopped: true });
    const fallback = screen.getByRole('button', { name: 'View deletion receipts' });
    const opener = await openSidebarReceipt(actor);
    const dialog = await screen.findByRole('dialog', { name: 'Sandbox deletion stopped' });
    if (availability === 'removed') opener.remove();
    if (availability === 'disabled') opener.setAttribute('disabled', '');
    if (availability === 'hidden') opener.hidden = true;
    await actor.click(within(dialog).getByText('Close', { selector: 'button' }));
    await waitFor(() => expect(availability === 'available' ? opener : fallback).toHaveFocus());
    expect(document.body).not.toHaveFocus();
  },
);
