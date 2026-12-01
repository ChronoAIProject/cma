import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AgentFileError, type AgentFileEntry, type AgentFilesClient } from '../../api/agentFiles';
import { FileExplorer } from './AgentFiles';

function openFiles(list: AgentFilesClient['list'], options?: Partial<AgentFilesClient>) {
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
    ...options,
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

it('names a confirmed create collision, preserves the draft and opens the original', async () => {
  const file: AgentFileEntry = {
    path: 'hello.txt',
    name: 'hello.txt',
    kind: 'file',
    size_bytes: 5,
    hidden: false,
  };
  const write = vi
    .fn()
    .mockRejectedValueOnce(
      new AgentFileError(
        'A file or folder already has that name. Choose a different name.',
        409,
        'file_name_taken',
      ),
    )
    .mockRejectedValueOnce(
      new AgentFileError('The file changed; refresh before saving.', 409, 'file_conflict'),
    );
  const user = openFiles(
    vi.fn(async () => [file]),
    {
      write,
      read: vi.fn(async () => ({
        path: file.path,
        content_base64: btoa('hello'),
        size_bytes: 5,
        sha256: 'a'.repeat(64),
      })),
    },
  );
  const originalFile = await screen.findByRole('button', { name: file.name });
  await user.click(screen.getByRole('button', { name: 'New file' }));
  const name = screen.getByRole('textbox', { name: 'File name' });
  expect(name).toHaveFocus();
  await user.type(name, file.name);
  await user.keyboard('{Enter}');
  expect(await screen.findByRole('alert')).toHaveTextContent('already has that name');
  expect(name).toHaveFocus();
  expect(name).toHaveValue(file.name);
  expect(write).toHaveBeenLastCalledWith(
    'agent-one',
    { path: file.path, content_base64: '', directory: false },
    expect.any(Object),
  );
  await user.keyboard('{Enter}');
  expect(await screen.findByRole('alert')).toHaveTextContent('file changed');
  expect(name).toHaveFocus();
  await user.tab();
  expect(screen.getByRole('button', { name: 'Cancel' })).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(screen.getByRole('button', { name: 'New file' })).toHaveFocus();
  await user.tab();
  expect(screen.getByRole('button', { name: 'New folder' })).toHaveFocus();
  await user.click(originalFile);
  expect(await screen.findByRole('textbox', { name: 'Contents of hello.txt' })).toHaveValue(
    'hello',
  );
});
