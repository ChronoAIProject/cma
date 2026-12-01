import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AgentFileError, type AgentFilesClient } from '../../api/agentFiles';
import { FileExplorer } from './AgentFiles';

function openFiles(list: AgentFilesClient['list']) {
  const client: AgentFilesClient = {
    list,
    read: vi.fn(async (_agent, path) => ({
      path,
      content_base64: '',
      size_bytes: 0,
      sha256: 'a'.repeat(64),
    })),
    write: vi.fn(async (_agent, input) => ({
      path: input.path,
      size_bytes: 0,
      sha256: 'a'.repeat(64),
    })),
    download: vi.fn(async () => new Blob()),
    remove: vi.fn(async () => {}),
  };
  render(<FileExplorer client={client} agentId="agent-one" readOnly={false} onClose={vi.fn()} />);
  return userEvent.setup();
}

it('returns focus to Refresh files when a keyboard user dismisses an error', async () => {
  const user = openFiles(
    vi
      .fn()
      .mockRejectedValue(new AgentFileError('Runtime unavailable.', 409, 'file_runtime_not_ready')),
  );
  const alert = await screen.findByRole('alert');
  const dismiss = within(alert).getByRole('button', { name: 'Dismiss' });
  dismiss.focus();
  await user.keyboard('{Enter}');

  expect(alert).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Refresh files' })).toHaveFocus();
  await user.tab();
  expect(screen.getByRole('button', { name: 'Sandbox root /home/' })).toHaveFocus();
});

it('keeps the keyboard in Files when a file creation notice is dismissed', async () => {
  const user = openFiles(vi.fn(async () => []));
  const create = screen.getByRole('button', { name: 'New file' });
  await user.click(create);
  await user.type(screen.getByRole('textbox', { name: 'File name' }), 'notes.txt');
  await user.click(screen.getByRole('button', { name: /^Create$/ }));
  const notice = (await screen.findByText('File created.')).closest('[role="status"]')!;
  const dismiss = within(notice as HTMLElement).getByRole('button', { name: 'Dismiss' });
  dismiss.focus();
  await user.keyboard(' ');

  expect(notice).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Refresh files' })).toHaveFocus();
  await user.tab();
  expect(create).toHaveFocus();
});

it('focuses Show hidden if access loss disables Refresh files', async () => {
  const user = openFiles(
    vi.fn().mockRejectedValue(new AgentFileError('Access refused.', 403, 'forbidden')),
  );
  const alert = await screen.findByRole('alert');
  expect(screen.getByRole('button', { name: 'Refresh files' })).toBeDisabled();
  const dismiss = within(alert).getByRole('button', { name: 'Dismiss' });
  dismiss.focus();
  await user.keyboard('{Enter}');

  expect(screen.getByRole('checkbox', { name: 'Show hidden' })).toHaveFocus();
});
