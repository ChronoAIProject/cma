import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AgentFileError, type AgentFilesClient } from '../../api/agentFiles';
import { FileExplorer } from './FileExplorer';

async function fixture(renameEnabled = true, readOnly = false, select = true) {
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
  const view = render(
    <FileExplorer
      client={client}
      agentId="agent"
      readOnly={readOnly}
      renameEnabled={renameEnabled}
      onClose={vi.fn()}
    />,
  );
  const user = userEvent.setup();
  const row = await screen.findByRole('button', { name: 'notes.txt' });
  if (select) {
    await user.click(row);
    await screen.findByRole('textbox', { name: 'Contents of notes.txt' });
  }
  return { user, rename, client, list, view };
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

it.each(['F2', 'context menu'] as const)('renames from the file row using %s', async (entry) => {
  const { user, rename, client } = await fixture();
  const row = screen.getByRole('button', { name: 'notes.txt' });
  if (entry === 'F2') {
    row.focus();
    await user.keyboard('{F2}');
  } else {
    fireEvent.contextMenu(row);
    await user.click(screen.getByRole('menuitem', { name: 'Rename' }));
  }
  const name = screen.getByRole('textbox', { name: 'New file name' });
  expect(name).toHaveFocus();
  await user.clear(name);
  await user.type(name, 'notes-old.txt{Enter}');
  expect(await screen.findByRole('textbox', { name: 'Contents of notes-old.txt' })).toHaveValue(
    'hello',
  );
  await waitFor(() => expect(screen.getByRole('button', { name: 'notes-old.txt' })).toHaveFocus());
  expect(rename).toHaveBeenCalledOnce();
  expect(client.write).not.toHaveBeenCalled();
  expect(client.remove).not.toHaveBeenCalled();
});

it('cancels keyboard rename and the context menu back to the source row', async () => {
  const { user, rename } = await fixture();
  const row = screen.getByRole('button', { name: 'notes.txt' });
  row.focus();
  await user.keyboard('{Shift>}{F10}{/Shift}');
  expect(screen.getByRole('menuitem', { name: 'Rename' })).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(row).toHaveFocus();
  await user.keyboard('{F2}');
  expect(screen.getByRole('textbox', { name: 'New file name' })).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('textbox', { name: 'New file name' })).toBeNull();
  expect(row).toHaveFocus();
  expect(rename).not.toHaveBeenCalled();
});

it.each([
  [false, false],
  [true, true],
])('blocks row rename with gate %s and read-only %s', async (enabled, readOnly) => {
  const { user, rename } = await fixture(enabled, readOnly);
  const row = screen.getByRole('button', { name: 'notes.txt' });
  row.focus();
  await user.keyboard('{F2}');
  fireEvent.contextMenu(row);
  expect(screen.queryByRole('menu')).toBeNull();
  expect(screen.queryByRole('textbox', { name: 'New file name' })).toBeNull();
  expect(rename).not.toHaveBeenCalled();
});

it('preserves unsaved changes when row rename is requested', async () => {
  const { user, rename } = await fixture();
  const contents = screen.getByRole('textbox', { name: 'Contents of notes.txt' });
  await user.type(contents, ' unsaved');
  const row = screen.getByRole('button', { name: 'notes.txt' });
  row.focus();
  await user.keyboard('{F2}');
  fireEvent.contextMenu(row);
  const item = screen.getByRole('menuitem', { name: /Rename.*Save or reload/ });
  expect(item).toHaveAttribute('aria-disabled', 'true');
  await user.click(item);
  expect(screen.queryByRole('textbox', { name: 'New file name' })).toBeNull();
  expect(contents).toHaveValue('hello unsaved');
  expect(rename).not.toHaveBeenCalled();
});

it('opens the right-clicked file before renaming when no preview is selected', async () => {
  const { user, rename } = await fixture(true, false, false);
  fireEvent.contextMenu(screen.getByRole('button', { name: 'notes.txt' }));
  await user.click(screen.getByRole('menuitem', { name: 'Rename' }));
  const name = screen.getByRole('textbox', { name: 'New file name' });
  expect(name).toHaveFocus();
  expect(name).toHaveValue('notes.txt');
  await user.clear(name);
  await user.type(name, 'notes-old.txt{Enter}');
  expect(await screen.findByRole('textbox', { name: 'Contents of notes-old.txt' })).toHaveValue(
    'hello',
  );
  expect(rename).toHaveBeenCalledOnce();
});

it('shares one editor across toolbar and row actions and restores the toolbar on cancel', async () => {
  const { user, rename } = await fixture();
  const toolbar = screen.getByRole('button', { name: 'Rename file' });
  await user.click(toolbar);
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(toolbar).toHaveFocus();
  const row = screen.getByRole('button', { name: 'notes.txt' });
  row.focus();
  await user.keyboard('{F2}');
  expect(screen.getAllByRole('textbox', { name: 'New file name' })).toHaveLength(1);
  expect(toolbar).toBeDisabled();
  await user.click(toolbar);
  expect(screen.getAllByRole('textbox', { name: 'New file name' })).toHaveLength(1);
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(row).toHaveFocus();
  expect(rename).not.toHaveBeenCalled();
});

it.each(['menu', 'editor'] as const)(
  'removes an open %s when rename capability is revoked',
  async (surface) => {
    const { user, rename, client, view } = await fixture();
    const row = screen.getByRole('button', { name: 'notes.txt' });
    fireEvent.contextMenu(row);
    if (surface === 'editor') await user.click(screen.getByRole('menuitem', { name: 'Rename' }));
    view.rerender(
      <FileExplorer
        client={client}
        agentId="agent"
        readOnly={false}
        renameEnabled={false}
        onClose={vi.fn()}
      />,
    );
    expect(screen.queryByRole('menu')).toBeNull();
    expect(screen.queryByRole('textbox', { name: 'New file name' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Rename file' })).toBeNull();
    expect(rename).not.toHaveBeenCalled();
  },
);

it('keeps folder and symlink rows outside the file rename action', async () => {
  const { user, rename, list } = await fixture();
  list.mockResolvedValueOnce([
    { path: 'folder', name: 'folder', kind: 'directory', hidden: false, size_bytes: 0 },
    { path: 'link', name: 'link', kind: 'symlink', hidden: false, size_bytes: 0 },
  ]);
  await user.click(screen.getByRole('button', { name: 'Refresh files' }));
  for (const name of ['folder', 'link']) {
    const row = screen.getByRole('button', { name });
    fireEvent.keyDown(row, { key: 'F2' });
    fireEvent.contextMenu(row);
  }
  expect(screen.queryByRole('menu')).toBeNull();
  expect(screen.queryByRole('textbox', { name: 'New file name' })).toBeNull();
  expect(rename).not.toHaveBeenCalled();
});
