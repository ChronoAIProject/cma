import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AgentFileError, type AgentFileEntry, type AgentFilesClient } from '../../api/agentFiles';
import { FileExplorer } from './FileExplorer';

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
  return { user: userEvent.setup(), write: client.write };
}

it('returns focus to Refresh files when a keyboard user dismisses an error', async () => {
  const { user } = openFiles(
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
  const { user } = openFiles(vi.fn(async () => []));
  const create = screen.getByRole('button', { name: 'New file' });
  await user.click(create);
  await user.type(screen.getByRole('textbox', { name: 'File name' }), 'notes.txt');
  await user.click(screen.getByRole('button', { name: /^Create$/ }));
  const notice = (await screen.findByText('File created.')).closest('[role="status"]')!;
  expect(create).toHaveFocus();
  const dismiss = within(notice as HTMLElement).getByRole('button', { name: 'Dismiss' });
  dismiss.focus();
  await user.keyboard(' ');

  expect(notice).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Refresh files' })).toHaveFocus();
  await user.tab();
  expect(create).toHaveFocus();
});

it('focuses Show hidden if access loss disables Refresh files', async () => {
  const { user } = openFiles(
    vi.fn().mockRejectedValue(new AgentFileError('Access refused.', 403, 'forbidden')),
  );
  const alert = await screen.findByRole('alert');
  expect(screen.getByRole('button', { name: 'Refresh files' })).toBeDisabled();
  const dismiss = within(alert).getByRole('button', { name: 'Dismiss' });
  dismiss.focus();
  await user.keyboard('{Enter}');

  expect(screen.getByRole('checkbox', { name: 'Show hidden' })).toHaveFocus();
});

const creationForms = [
  { trigger: 'New file', label: 'File name', next: 'New folder' },
  { trigger: 'New folder', label: 'Folder name', next: 'Upload' },
];

it.each(creationForms)(
  'keeps the active $trigger draft and its validation',
  async ({ trigger, label }) => {
    const { user, write } = openFiles(vi.fn(async () => []));
    const opener = screen.getByRole('button', { name: trigger });
    await user.click(opener);
    const field = screen.getByRole('textbox', { name: label });
    const create = screen.getByRole('button', { name: /^Create$/ });
    await user.type(field, 'draft-name');
    await user.click(opener);
    expect(field).toHaveValue('draft-name');
    expect(field).toHaveFocus();
    expect(create).toBeEnabled();
    await user.type(field, '/');
    opener.focus();
    await user.keyboard('{Enter}');
    expect(field).toHaveValue('draft-name/');
    expect(field).toHaveFocus();
    expect(field).toHaveAttribute('aria-invalid', 'true');
    expect(create).toBeDisabled();
    expect(write).not.toHaveBeenCalled();
  },
);

it.each(creationForms)(
  'returns to $trigger after cancelling empty, valid and invalid forms',
  async ({ trigger, label, next }) => {
    const { user, write } = openFiles(vi.fn(async () => []));
    const opener = screen.getByRole('button', { name: trigger });
    for (const draft of ['', 'draft-name', 'invalid/name']) {
      opener.focus();
      await user.keyboard('{Enter}');
      const field = screen.getByRole('textbox', { name: label });
      expect(field).toHaveValue('');
      if (draft) await user.type(field, draft);
      screen.getByRole('button', { name: 'Cancel' }).focus();
      await user.keyboard('{Enter}');
      expect(field).not.toBeInTheDocument();
      expect(opener).toHaveFocus();
      await user.tab();
      expect(screen.getByRole('button', { name: next })).toHaveFocus();
    }
    expect(screen.getByRole('dialog', { name: 'Files' })).toBeVisible();
    expect(write).not.toHaveBeenCalled();
  },
);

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
  const { user } = openFiles(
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
