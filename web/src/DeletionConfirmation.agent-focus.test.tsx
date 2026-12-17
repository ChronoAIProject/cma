import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { DeletionConfirmation } from './DeletionConfirmation';
import { observeDeletion } from './deletion';
import { AGENT_DETAIL, agentClient } from './test/agent';
import { sandboxFixture } from './test/hierarchy';

it('keeps focus within the confirmation when a fresh read blocks Agent deletion', async () => {
  const onConfirm = vi.fn();
  let sandbox = { ...sandboxFixture('active'), owner: 'owner' };
  const client = agentClient({
    readAgent: async () => ({ ...AGENT_DETAIL, status: 'stopped' }),
    readSandbox: async () => sandbox,
  });
  const action = { kind: 'delete_agent', agentId: AGENT_DETAIL.id } as const;
  const read = () =>
    observeDeletion(client, action, new AbortController().signal, false, [], [], {
      viewerId: 'owner',
      permissions: { deleteAgent: true, stopAgent: true },
    });
  const props = {
    client,
    viewerId: 'owner',
    action,
    enabled: true,
    readError: undefined,
    commandError: undefined,
    onCancel: vi.fn(),
    onConfirm,
  };
  const { rerender } = render(<DeletionConfirmation {...props} observation={await read()} />);
  const dialog = screen.getByRole('dialog', { name: 'Delete Agent' });
  await userEvent.click(within(dialog).getByRole('checkbox'));
  const confirm = within(dialog).getByRole('button', { name: 'Delete Agent' });
  expect(confirm).toBeEnabled();
  confirm.focus();

  sandbox = { ...sandboxFixture('pausing'), owner: 'owner' };
  rerender(<DeletionConfirmation {...props} observation={await read()} />);
  expect(confirm).toHaveAttribute('aria-disabled', 'true');
  expect(within(dialog).getByRole('status')).toHaveTextContent(
    'Wait for the Sandbox to finish pausing. Resume it before deleting this Agent and its Worktree.',
  );
  expect(confirm).toHaveFocus();
  await userEvent.keyboard('{Enter}');
  expect(onConfirm).not.toHaveBeenCalled();

  const focused = document.activeElement;
  sandbox = { ...sandboxFixture('paused'), owner: 'owner' };
  rerender(<DeletionConfirmation {...props} observation={await read()} />);
  expect(within(dialog).getByRole('status')).toHaveTextContent(
    'Resume the Sandbox before deleting this Agent and its Worktree.',
  );
  expect(document.activeElement).toBe(focused);
});
