import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { FileExplorer } from './AgentFiles';
import {
  AgentFileError,
  fileBase64,
  type AgentFilesClient,
  type AgentFileEntry,
} from '../../api/agentFiles';
const file: AgentFileEntry = {
  path: 'hello.txt',
  name: 'hello.txt',
  kind: 'file',
  size_bytes: 5,
  hidden: false,
};
const hidden: AgentFileEntry = {
  path: '.codex',
  name: '.codex',
  kind: 'directory',
  size_bytes: 0,
  hidden: true,
};
const encode = (text: string) => fileBase64(new TextEncoder().encode(text));
const original = {
  path: file.path,
  size_bytes: 5,
  sha256: 'a'.repeat(64),
  content_base64: encode('hello'),
};
function fixture(
  readOnly = false,
  overrides: Partial<AgentFilesClient> = {},
  beginDownload?: () => (message: string) => void,
) {
  const user = userEvent.setup({ delay: null });
  const client: AgentFilesClient = {
    list: vi.fn(async (_id, path) => (path === '' ? [file, hidden] : [])),
    read: vi.fn(async () => original),
    download: vi.fn(async () => new Blob(['hello'])),
    write: vi.fn(async (_id, input) => ({
      path: input.path,
      size_bytes: 5,
      sha256: 'b'.repeat(64),
    })),
    remove: vi.fn(async () => {}),
    ...overrides,
  };
  const onClose = vi.fn();
  const onAccessChanged = vi.fn();
  const explorer = (active: boolean, publish?: typeof beginDownload) => (
    <FileExplorer
      client={client}
      agentId="agent-one"
      readOnly={readOnly}
      active={active}
      onClose={onClose}
      onAccessChanged={onAccessChanged}
      beginDownload={publish}
    />
  );
  const view = render(explorer(true, beginDownload));
  return { client, onClose, onAccessChanged, view, explorer, user, ...fileRegions() };
}
function fileRegions() {
  const dialog = within(screen.getByRole('dialog', { name: 'Files' }));
  const tree = within(dialog.getByRole('navigation', { name: 'File explorer' }));
  const preview = within(dialog.getByRole('region', { name: 'File preview' }));
  return { dialog, tree, preview };
}
it('loads only home root, reveals hidden folders on demand and opens text', async () => {
  const { client, user, dialog, tree, preview } = fixture();
  await tree.findByRole('button', { name: 'hello.txt' });
  expect(screen.queryByRole('button', { name: '.codex' })).not.toBeInTheDocument();
  expect(client.list).toHaveBeenCalledTimes(1);
  await user.click(dialog.getByRole('checkbox', { name: 'Show hidden' }));
  await user.click(tree.getByRole('button', { name: '.codex' }));
  expect(client.list).toHaveBeenLastCalledWith(
    'agent-one',
    '.codex',
    expect.objectContaining({ signal: expect.any(AbortSignal) }),
  );
  await user.click(tree.getByRole('button', { name: 'hello.txt' }));
  expect(await preview.findByRole('textbox', { name: 'Contents of hello.txt' })).toHaveValue(
    'hello',
  );
});
it('saves with original version and keeps draft after a concurrent edit conflict', async () => {
  const write = vi
    .fn()
    .mockRejectedValue(
      new AgentFileError('The file changed; refresh before saving.', 409, 'file_conflict'),
    );
  const { user, dialog, tree, preview } = fixture(false, { write });
  await user.click(await tree.findByRole('button', { name: 'hello.txt' }));
  const editor = await preview.findByRole('textbox', { name: 'Contents of hello.txt' });
  fireEvent.change(editor, { target: { value: 'updated' } });
  await user.click(preview.getByRole('button', { name: 'Save' }));
  expect(write).toHaveBeenCalledWith(
    'agent-one',
    expect.objectContaining({
      path: file.path,
      expected_sha256: original.sha256,
      content_base64: encode('updated'),
    }),
    expect.any(Object),
  );
  expect(await dialog.findByRole('alert')).toHaveTextContent('file changed');
  expect(editor).toHaveValue('updated');
  expect(preview.getByLabelText('Unsaved changes')).toBeInTheDocument();
});
it('view-only allows preview/download and exposes no mutations', async () => {
  const { client, user, tree, preview } = fixture(true);
  await user.click(await tree.findByRole('button', { name: 'hello.txt' }));
  expect(await preview.findByRole('textbox', { name: 'Contents of hello.txt' })).toHaveAttribute(
    'readonly',
  );
  for (const name of ['New file', 'New folder', 'Upload', 'Save', 'Delete file'])
    expect(screen.queryByRole('button', { name })).not.toBeInTheDocument();
  expect(preview.getByRole('button', { name: 'Download file' })).toBeEnabled();
  expect(client.write).not.toHaveBeenCalled();
  expect(client.remove).not.toHaveBeenCalled();
});
it.each(['shared permission refresh', 'closed computer', 'standalone Files'] as const)(
  'reports an abort during %s before the download promise settles',
  async (scenario) => {
    const publish = vi.fn();
    const replacement = vi.fn(() => vi.fn());
    const begin = vi.fn(() => publish);
    const shared = scenario !== 'standalone Files';
    const suspended = scenario === 'shared permission refresh';
    let finish!: (blob: Blob) => void;
    const pending = new Promise<Blob>((resolve) => {
      finish = resolve;
    });
    const download = vi.fn<AgentFilesClient['download']>().mockReturnValue(pending);
    const { view, explorer, onAccessChanged, user, tree, preview } = fixture(
      true,
      { download },
      shared ? begin : undefined,
    );
    await user.click(await tree.findByRole('button', { name: 'hello.txt' }));
    await preview.findByRole('textbox', { name: 'Contents of hello.txt' });
    await user.click(preview.getByRole('button', { name: 'Download file' }));
    expect(download).toHaveBeenCalledOnce();
    const signal = download.mock.calls[0]?.[2]?.signal;
    expect(signal?.aborted).toBe(false);
    view.rerender(explorer(false, suspended ? replacement : undefined));
    expect(signal?.aborted).toBe(true);
    const message = 'Download was interrupted. Try downloading the file again.';
    if (suspended) expect(publish).toHaveBeenCalledExactlyOnceWith(message);
    else expect(publish).not.toHaveBeenCalled();
    expect(replacement).not.toHaveBeenCalled();

    view.rerender(explorer(true, shared ? begin : undefined));
    if (!suspended) {
      const dialog = within(screen.getByRole('dialog', { name: 'Files' }));
      expect(dialog.getByRole('alert')).toHaveTextContent(message);
      await user.click(dialog.getByRole('button', { name: 'Dismiss' }));
    }
    await act(async () => finish(new Blob(['hello'])));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(publish).toHaveBeenCalledTimes(suspended ? 1 : 0);
    expect(onAccessChanged).not.toHaveBeenCalled();
  },
);
it('copies the selected absolute path without writing file contents', async () => {
  const { client, user, tree, preview } = fixture(true);
  const clipboard = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
  await user.click(await tree.findByRole('button', { name: 'hello.txt' }));
  await user.click(preview.getByRole('button', { name: 'Copy path' }));
  expect(clipboard).toHaveBeenCalledExactlyOnceWith('/home/hello.txt');
  expect(await preview.findByText('Path copied.')).toBeVisible();
  expect(client.write).not.toHaveBeenCalled();
  expect(client.remove).not.toHaveBeenCalled();
});
it('confirms draft discard and deletion inline without nested dialogs', async () => {
  const { onClose, client, user, dialog, tree, preview } = fixture();
  await user.click(await tree.findByRole('button', { name: 'hello.txt' }));
  fireEvent.change(await preview.findByRole('textbox', { name: 'Contents of hello.txt' }), {
    target: { value: 'draft' },
  });
  await user.click(dialog.getByRole('button', { name: 'Close' }));
  expect(onClose).not.toHaveBeenCalled();
  expect(dialog.getByRole('alert')).toHaveTextContent('Discard');
  expect(screen.getAllByRole('dialog')).toHaveLength(1);
  await user.click(dialog.getByRole('button', { name: 'Cancel' }));
  const trigger = preview.getByRole('button', { name: 'Delete file' });
  await user.click(trigger);
  const cancel = dialog.getByRole('button', { name: 'Cancel' });
  expect(cancel).toHaveFocus();
  await user.tab();
  expect(dialog.getByRole('button', { name: 'Confirm' })).toHaveFocus();
  await user.tab({ shift: true });
  await user.keyboard('{Enter}');
  expect(trigger).toHaveFocus();
  expect(client.remove).not.toHaveBeenCalled();
  await user.keyboard('{Enter}');
  expect(dialog.getByRole('alert')).toHaveTextContent('Delete /home/hello.txt');
  await user.tab();
  await user.keyboard('{Enter}');
  await waitFor(() =>
    expect(client.remove).toHaveBeenCalledWith('agent-one', file.path, false, expect.any(Object)),
  );
});
it('creates folders with create-only intent', async () => {
  const { client, user, dialog, tree } = fixture();
  await tree.findByRole('button', { name: 'hello.txt' });
  await user.click(dialog.getByRole('button', { name: 'New folder' }));
  const input = dialog.getByRole('textbox', { name: 'Folder name' });
  const form = within(input.closest('form')!);
  await user.type(input, 'research');
  await user.click(form.getByRole('button', { name: /^Create$/ }));
  await waitFor(() =>
    expect(client.write).toHaveBeenCalledWith(
      'agent-one',
      { path: 'research', content_base64: '', directory: true },
      expect.any(Object),
    ),
  );
});
it('preserves an unrelated file and its unsaved draft when deleting a folder', async () => {
  let folderExists = true;
  const folder = { ...hidden, path: 'unrelated', name: 'unrelated', hidden: false };
  const { client, user, dialog, tree, preview } = fixture(false, {
    list: vi.fn(async (_id, path) =>
      path === '' ? [file, ...(folderExists ? [folder] : [])] : [],
    ),
    remove: vi.fn(async () => {
      folderExists = false;
    }),
  });
  await user.click(await tree.findByRole('button', { name: 'hello.txt' }));
  const editor = await preview.findByRole('textbox', { name: 'Contents of hello.txt' });
  fireEvent.change(editor, { target: { value: 'Keep my unsaved work' } });
  await user.click(tree.getByRole('button', { name: 'unrelated' }));
  await user.click(dialog.getByRole('button', { name: 'Delete folder' }));
  await user.click(dialog.getByRole('button', { name: 'Confirm' }));
  await waitFor(() =>
    expect(screen.queryByRole('button', { name: 'unrelated' })).not.toBeInTheDocument(),
  );
  expect(editor).toBeInTheDocument();
  expect(editor).toHaveValue('Keep my unsaved work');
  expect(preview.getByLabelText('Unsaved changes')).toBeInTheDocument();
  expect(client.remove).toHaveBeenCalledWith('agent-one', 'unrelated', true, expect.any(Object));
  await user.click(preview.getByRole('button', { name: 'Save' }));
  await waitFor(() =>
    expect(client.write).toHaveBeenCalledWith(
      'agent-one',
      expect.objectContaining({
        path: file.path,
        content_base64: encode('Keep my unsaved work'),
        expected_sha256: original.sha256,
      }),
      expect.any(Object),
    ),
  );
});
it('lets an unrelated file read finish after a folder is deleted', async () => {
  let finish!: (content: typeof original) => void;
  let signal: AbortSignal | undefined;
  const { user, dialog, tree, preview } = fixture(false, {
    read: vi.fn((_id, _path, options) => {
      signal = options?.signal;
      return new Promise<typeof original>((resolve) => {
        finish = resolve;
      });
    }),
  });
  await user.click(dialog.getByRole('checkbox', { name: 'Show hidden' }));
  await user.click(await tree.findByRole('button', { name: '.codex' }));
  await user.click(dialog.getByRole('button', { name: 'Delete folder' }));
  // The current selection can change while the inline confirmation remains open.
  await user.click(tree.getByRole('button', { name: 'hello.txt' }));
  await user.click(dialog.getByRole('button', { name: 'Confirm' }));
  await dialog.findByText('Deleted.');
  expect(signal?.aborted).toBe(false);
  finish(original);
  expect(await preview.findByRole('textbox', { name: 'Contents of hello.txt' })).toHaveValue(
    'hello',
  );
});
it('clears the selected preview when its containing folder is deleted', async () => {
  const nested = { ...file, path: '.codex/hello.txt' };
  const { client, user, dialog, tree, preview } = fixture(false, {
    list: vi.fn(async (_id, path) => (path === '' ? [hidden] : [nested])),
    read: vi.fn(async () => ({ ...original, path: nested.path })),
  });
  await user.click(dialog.getByRole('checkbox', { name: 'Show hidden' }));
  await user.click(await tree.findByRole('button', { name: '.codex' }));
  await user.click(await tree.findByRole('button', { name: 'hello.txt' }));
  await preview.findByRole('textbox', { name: 'Contents of hello.txt' });
  await user.click(dialog.getByRole('button', { name: 'Delete folder' }));
  await user.click(dialog.getByRole('button', { name: 'Confirm' }));
  await dialog.findByText('Deleted.');
  expect(screen.queryByRole('textbox', { name: 'Contents of hello.txt' })).not.toBeInTheDocument();
  expect(client.remove).toHaveBeenCalledWith('agent-one', '.codex', true, expect.any(Object));
});
it('clears file data and mutations after access revocation', async () => {
  const { onAccessChanged, user, dialog, tree } = fixture(false, {
    read: vi.fn().mockRejectedValue(new AgentFileError('Access removed.', 403)),
  });
  await user.click(await tree.findByRole('button', { name: 'hello.txt' }));
  await dialog.findByRole('alert');
  expect(onAccessChanged).toHaveBeenCalledOnce();
  expect(screen.queryByRole('button', { name: 'hello.txt' })).not.toBeInTheDocument();
  expect(screen.queryByRole('textbox', { name: /Contents/ })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Upload' })).not.toBeInTheDocument();
  expect(dialog.getByText('Access unavailable')).toBeVisible();
  expect(screen.queryByText('View only')).not.toBeInTheDocument();
  expect(dialog.getByRole('button', { name: 'Refresh files' })).toBeDisabled();
});
it('uploads a selected file without overwriting an existing version', async () => {
  const { client, dialog, tree } = fixture();
  await tree.findByRole('button', { name: 'hello.txt' });
  const upload = new File(['sample'], 'note.md', { type: 'text/markdown' });
  Object.defineProperty(upload, 'arrayBuffer', {
    value: async () => new TextEncoder().encode('sample').buffer,
  });
  fireEvent.change(dialog.getByLabelText('Upload files'), { target: { files: [upload] } });
  await waitFor(() =>
    expect(client.write).toHaveBeenCalledWith(
      'agent-one',
      { path: 'note.md', content_base64: encode('sample') },
      expect.any(Object),
    ),
  );
});

it('keeps the selected file stable while its save is pending', async () => {
  let finish!: (value: { path: string; size_bytes: number; sha256: string }) => void;
  const write = vi.fn(
    () =>
      new Promise<{ path: string; size_bytes: number; sha256: string }>((resolve) => {
        finish = resolve;
      }),
  );
  const { user, tree, preview } = fixture(false, { write });
  await user.click(await tree.findByRole('button', { name: 'hello.txt' }));
  fireEvent.change(await preview.findByRole('textbox', { name: 'Contents of hello.txt' }), {
    target: { value: 'saved draft' },
  });
  await user.click(preview.getByRole('button', { name: 'Save' }));
  expect(tree.getByRole('button', { name: 'hello.txt' })).toBeDisabled();
  expect(tree.getByRole('button', { name: 'Sandbox root /home/' })).toBeDisabled();
  finish({ path: 'hello.txt', size_bytes: 11, sha256: 'b'.repeat(64) });
  await waitFor(() => expect(tree.getByRole('button', { name: 'hello.txt' })).toBeEnabled());
  expect(preview.getByRole('textbox', { name: 'Contents of hello.txt' })).toHaveValue(
    'saved draft',
  );
});

it.each(['../qa2.txt', 'folder/file.txt', 'folder\\file.txt', '.', '..', 'bad\u0001name', '   '])(
  'rejects invalid names before submit and allows correction: %j',
  async (name) => {
    const { client, user, dialog, tree } = fixture();
    await tree.findByRole('button', { name: 'hello.txt' });
    await user.click(dialog.getByRole('button', { name: 'New file' }));
    const input = dialog.getByRole('textbox', { name: 'File name' });
    const form = within(input.closest('form')!);
    fireEvent.change(input, { target: { value: name } });
    const submit = form.getByRole('button', { name: /^Create$/ });
    expect(submit).toBeDisabled();
    expect(input).toHaveAttribute('aria-invalid', 'true');
    expect(input).toHaveAccessibleDescription(
      'Enter a file or folder name without path separators.',
    );
    fireEvent.submit(submit.closest('form')!);
    expect(client.write).not.toHaveBeenCalled();
    expect(input).toHaveFocus();
    fireEvent.change(input, { target: { value: 'valid-note.txt' } });
    expect(submit).toBeEnabled();
    expect(input).not.toHaveAttribute('aria-invalid', 'true');
    await user.click(submit);
    await waitFor(() =>
      expect(client.write).toHaveBeenCalledExactlyOnceWith(
        'agent-one',
        { path: 'valid-note.txt', content_base64: '', directory: false },
        expect.any(Object),
      ),
    );
  },
);

it('keeps invalid names disabled after a server rejection without losing the editable name', async () => {
  const { client, user, dialog, tree } = fixture(false, {
    write: vi.fn().mockRejectedValue(new AgentFileError('Name already exists.', 409)),
  });
  await tree.findByRole('button', { name: 'hello.txt' });
  await user.click(dialog.getByRole('button', { name: 'New folder' }));
  const input = dialog.getByRole('textbox', { name: 'Folder name' });
  const form = within(input.closest('form')!);
  fireEvent.change(input, { target: { value: 'existing' } });
  await user.click(form.getByRole('button', { name: /^Create$/ }));
  await dialog.findByText('Name already exists.');
  expect(input).toHaveValue('existing');
  fireEvent.change(input, { target: { value: '../invalid' } });
  expect(form.getByRole('button', { name: /^Create$/ })).toBeDisabled();
  fireEvent.submit(input.closest('form')!);
  expect(client.write).toHaveBeenCalledTimes(1);
});

it('clears a failed listing alert once refreshing that folder succeeds', async () => {
  let failing = true;
  const list = vi.fn(async (_id: string, path: string) => {
    if (failing) throw new AgentFileError('Files are temporarily unavailable.', 503);
    return path === '' ? [file] : [];
  });
  const { user, dialog, tree } = fixture(false, { list });
  expect(await dialog.findByRole('alert')).toHaveTextContent('temporarily unavailable');
  failing = false;
  await user.click(dialog.getByRole('button', { name: 'Refresh files' }));
  await tree.findByRole('button', { name: 'hello.txt' });
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(dialog.getByRole('button', { name: 'New file' })).toBeEnabled();
});

it('blocks file mutations when the runtime is unavailable and restores them after refresh succeeds', async () => {
  const user = userEvent.setup({ delay: null });
  let unavailable = true;
  const nested = { ...file, path: 'project/hello.txt' };
  const client: AgentFilesClient = {
    list: vi.fn(async () => {
      if (unavailable)
        throw new AgentFileError('The Agent runtime is not ready.', 409, 'file_runtime_not_ready');
      return [nested];
    }),
    read: vi.fn(async () => ({ ...original, path: nested.path })),
    download: vi.fn(async () => new Blob(['hello'])),
    write: vi.fn(async () => ({ path: nested.path, size_bytes: 5, sha256: 'b'.repeat(64) })),
    remove: vi.fn(async () => {}),
  };
  render(
    <FileExplorer
      client={client}
      agentId="agent-one"
      initialDirectory="project"
      readOnly={false}
      onClose={vi.fn()}
    />,
  );
  const { dialog, tree } = fileRegions();
  expect(await dialog.findByRole('alert')).toHaveTextContent('The Agent runtime is not ready.');
  expect(dialog.getByText('Runtime unavailable')).toBeVisible();
  expect(screen.queryByText('View only')).not.toBeInTheDocument();
  expect(screen.queryByText('Access unavailable')).not.toBeInTheDocument();
  for (const label of ['New file', 'New folder', 'Upload', 'Save', 'Delete file', 'Delete folder'])
    expect(screen.queryByRole('button', { name: label })).not.toBeInTheDocument();
  expect(dialog.getByRole('button', { name: 'Refresh files' })).toBeEnabled();
  const alert = dialog.getByRole('alert');
  await user.click(within(alert).getByRole('button', { name: 'Dismiss' }));
  expect(dialog.getByText('Runtime unavailable')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'New file' })).not.toBeInTheDocument();
  unavailable = false;
  await user.click(dialog.getByRole('button', { name: 'Refresh files' }));
  await tree.findByRole('button', { name: 'hello.txt' });
  expect(screen.queryByText('Runtime unavailable')).not.toBeInTheDocument();
  for (const label of ['New file', 'New folder', 'Upload', 'Delete folder'])
    expect(dialog.getByRole('button', { name: label })).toBeEnabled();
});
it('keeps a save failure visible when an unrelated folder refresh succeeds', async () => {
  const write = vi
    .fn()
    .mockRejectedValue(
      new AgentFileError('The file changed; refresh before saving.', 409, 'file_conflict'),
    );
  const { client, user, dialog, tree, preview } = fixture(false, { write });
  await user.click(await tree.findByRole('button', { name: 'hello.txt' }));
  const editor = await preview.findByRole('textbox', { name: 'Contents of hello.txt' });
  fireEvent.change(editor, { target: { value: 'updated' } });
  await user.click(preview.getByRole('button', { name: 'Save' }));
  expect(await dialog.findByRole('alert')).toHaveTextContent('file changed');
  await user.click(dialog.getByRole('button', { name: 'Refresh files' }));
  await waitFor(() => expect(client.list).toHaveBeenCalledTimes(2));
  expect(dialog.getByRole('alert')).toHaveTextContent('file changed');
});

it.each([
  ['a'.repeat(256) + '.txt', 'a'.repeat(251) + '.txt'],
  ['界'.repeat(86), '界'.repeat(85)],
])(
  'refuses a filename over the UTF-8 byte limit and allows the boundary',
  async (invalid, valid) => {
    const { client, user, dialog, tree } = fixture();
    await tree.findByRole('button', { name: 'hello.txt' });
    await user.click(dialog.getByRole('button', { name: 'New file' }));
    const input = dialog.getByRole('textbox', { name: 'File name' });
    const form = within(input.closest('form')!);
    fireEvent.change(input, { target: { value: invalid } });
    const submit = form.getByRole('button', { name: /^Create$/ });
    expect(submit).toBeDisabled();
    expect(input).toHaveAccessibleDescription(
      'File and folder names must be at most 255 UTF-8 bytes.',
    );
    fireEvent.submit(submit.closest('form')!);
    expect(client.write).not.toHaveBeenCalled();
    fireEvent.change(input, { target: { value: valid } });
    expect(submit).toBeEnabled();
    await user.click(submit);
    await waitFor(() =>
      expect(client.write).toHaveBeenCalledExactlyOnceWith(
        'agent-one',
        { path: valid, content_base64: '', directory: false },
        expect.any(Object),
      ),
    );
  },
);
