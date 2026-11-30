import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AgentFileError, type AgentFilesClient } from '../../api/agentFiles';
import { FileExplorer } from './FileExplorer';

async function fixture(renameEnabled = true, readOnly = false) {
  let path = 'notes.txt';
  const rename = vi.fn<NonNullable<AgentFilesClient['rename']>>(async (_agent, input) => {
    if (input.new_path === 'taken.txt')
      throw new AgentFileError('Choose a different name.', 409, 'file_name_taken');
    if (input.new_path === 'denied.txt')
      throw new AgentFileError(
        'Ask the owner to check permissions.',
        403,
        'file_rename_permission',
      );
    expect(input.path).toBe(path);
    path = input.new_path;
  });
  const list = vi.fn<AgentFilesClient['list']>(async () => [
    { path, name: path, kind: 'file', hidden: path.startsWith('.'), size_bytes: 5 },
  ]);
  const client: AgentFilesClient = {
    list,
    rename,
    read: vi.fn(async (_agent, path) => ({
      path,
      size_bytes: 5,
      sha256: 'a'.repeat(64),
      content_base64: 'aGVsbG8=',
    })),
    download: vi.fn(),
    write: vi.fn(),
    remove: vi.fn(),
  };
  render(
    <FileExplorer
      client={client}
      agentId="agent"
      readOnly={readOnly}
      renameEnabled={renameEnabled}
      onClose={vi.fn()}
    />,
  );
  const user = userEvent.setup();
  await user.click(await screen.findByRole('button', { name: 'notes.txt' }));
  await screen.findByRole('textbox', { name: 'Contents of notes.txt' });
  return { user, rename, client, list };
}

it.each([
  [false, false],
  [true, true],
])('hides Rename with gate %s and read-only %s', async (enabled, readOnly) => {
  await fixture(enabled, readOnly);
  expect(screen.queryByRole('button', { name: 'Rename file' })).toBeNull();
});

it('keeps the source after refusals and reloads the renamed file and its directory', async () => {
  const { user, rename, client } = await fixture();
  await user.click(screen.getByRole('button', { name: 'Rename file' }));
  const name = screen.getByRole('textbox', { name: 'New file name' });
  const submit = screen.getByRole('button', { name: 'Rename' });
  const fill = async (value: string) => {
    await user.clear(name);
    await user.type(name, value);
  };

  expect(submit).toBeDisabled();
  await fill('../invalid.txt');
  expect(submit).toBeDisabled();
  expect(name).toHaveAccessibleDescription(/without path separators/);
  expect(rename).not.toHaveBeenCalled();
  for (const [target, message] of [
    ['taken.txt', 'Choose a different name.'],
    ['denied.txt', 'Ask the owner to check permissions.'],
  ] as const) {
    await fill(target);
    await user.click(submit);
    expect(await screen.findByRole('alert')).toHaveTextContent(message);
    expect(name).toHaveFocus();
    expect(screen.getByRole('textbox', { name: 'Contents of notes.txt' })).toHaveValue('hello');
  }

  await fill('notes-old.txt');
  await user.click(submit);
  expect(await screen.findByRole('textbox', { name: 'Contents of notes-old.txt' })).toHaveValue(
    'hello',
  );
  expect(await screen.findByRole('button', { name: 'notes-old.txt' })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'notes.txt' })).toBeNull();
  expect(rename).toHaveBeenLastCalledWith(
    'agent',
    { path: 'notes.txt', new_path: 'notes-old.txt' },
    { signal: expect.any(AbortSignal) },
  );
  expect(client.write).not.toHaveBeenCalled();
  expect(client.remove).not.toHaveBeenCalled();
});

it('focuses the renamed file in the preview if hidden files are filtered from the tree', async () => {
  const { user } = await fixture();
  await user.click(screen.getByRole('button', { name: 'Rename file' }));
  const name = screen.getByRole('textbox', { name: 'New file name' });
  await user.clear(name);
  await user.type(name, '.notes.txt{Enter}');

  expect(await screen.findByRole('textbox', { name: 'Contents of .notes.txt' })).toHaveValue(
    'hello',
  );
  expect(screen.queryByRole('button', { name: '.notes.txt' })).toBeNull();
  expect(screen.getByText('.notes.txt', { selector: 'code' })).toHaveFocus();
});

it('keeps the directory refresh alert after a successful rename and retries only the listing', async () => {
  const { user, rename, list } = await fixture();
  const unavailable = new AgentFileError('Directory temporarily unavailable.', 503);
  list.mockRejectedValueOnce(unavailable).mockRejectedValueOnce(unavailable);
  await user.click(screen.getByRole('button', { name: 'Rename file' }));
  const name = screen.getByRole('textbox', { name: 'New file name' });
  await user.clear(name);
  await user.type(name, 'notes-old.txt{Enter}');

  expect(await screen.findByRole('textbox', { name: 'Contents of notes-old.txt' })).toHaveValue(
    'hello',
  );
  expect(screen.getByRole('status')).toHaveTextContent('File renamed.');
  expect(screen.getByRole('alert')).toHaveTextContent('Directory refresh failed');
  expect(screen.getByRole('button', { name: 'notes.txt' })).toBeVisible();
  expect(rename).toHaveBeenCalledTimes(1);

  const refresh = screen.getByRole('button', { name: 'Refresh files' });
  await user.click(refresh);
  expect(screen.getByRole('alert')).toHaveTextContent('Directory refresh failed');
  expect(screen.getByRole('status')).toHaveTextContent('File renamed.');
  await user.click(refresh);
  expect(await screen.findByRole('button', { name: 'notes-old.txt' })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'notes.txt' })).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(list).toHaveBeenCalledTimes(4);
  expect(rename).toHaveBeenCalledTimes(1);
});
