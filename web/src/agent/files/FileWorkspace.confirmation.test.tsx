import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { AgentFileError, type AgentFilesClient, type AgentFileEntry } from '../../api/agentFiles';
import { FileExplorer } from './FileExplorer';

const file: AgentFileEntry = {
  path: 'note.txt',
  name: 'note.txt',
  kind: 'file',
  size_bytes: 5,
  hidden: false,
};
const folder: AgentFileEntry = {
  path: 'project',
  name: 'project',
  kind: 'directory',
  size_bytes: 0,
  hidden: false,
};

function fixture() {
  const client: AgentFilesClient = {
    list: vi.fn(async (_agent, path) => (path === '' ? [file, folder] : [])),
    read: vi.fn(async () => ({
      path: file.path,
      size_bytes: 5,
      sha256: 'a'.repeat(64),
      content_base64: 'aGVsbG8=',
    })),
    download: vi.fn(async () => new Blob(['hello'])),
    write: vi.fn(),
    remove: vi.fn().mockResolvedValue(undefined),
  };
  const close = vi.fn();
  const view = (readOnly = false, active = true) => (
    <FileExplorer
      client={client}
      agentId="agent-one"
      readOnly={readOnly}
      active={active}
      onClose={close}
    />
  );
  const { rerender } = render(view());
  return {
    client,
    close,
    update: (readOnly: boolean, active = true) => rerender(view(readOnly, active)),
  };
}

it.each([
  { kind: 'file', entry: file },
  { kind: 'folder', entry: folder },
])(
  'requires fresh confirmation after write access returns for a $kind',
  async ({ kind, entry }) => {
    const { client, update } = fixture();
    fireEvent.click(await screen.findByRole('button', { name: entry.name }));
    fireEvent.click(await screen.findByRole('button', { name: `Delete ${kind}` }));
    expect(screen.getByRole('button', { name: 'Confirm' })).toBeEnabled();

    update(true);
    await waitFor(() =>
      expect(screen.queryByRole('button', { name: 'Confirm' })).not.toBeInTheDocument(),
    );
    expect(client.remove).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: 'Refresh files' })).toBeEnabled();
    expect(screen.getByRole('button', { name: file.name })).toBeEnabled();

    update(false);
    expect(screen.queryByRole('button', { name: 'Confirm' })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: `Delete ${kind}` }));
    fireEvent.click(screen.getByRole('button', { name: 'Confirm' }));
    await waitFor(() =>
      expect(client.remove).toHaveBeenCalledWith(
        'agent-one',
        entry.path,
        kind === 'folder',
        expect.any(Object),
      ),
    );
    expect(client.remove).toHaveBeenCalledOnce();
  },
);

it('keeps a pending discard usable after writes are withdrawn', async () => {
  const { client, close, update } = fixture();
  fireEvent.click(await screen.findByRole('button', { name: file.name }));
  const editor = await screen.findByRole('textbox', { name: 'Contents of note.txt' });
  fireEvent.change(editor, { target: { value: 'draft' } });
  fireEvent.click(screen.getByRole('button', { name: 'Close' }));
  update(true);
  expect(editor).toHaveValue('draft');
  expect(screen.getByRole('button', { name: 'Download file' })).toBeEnabled();
  fireEvent.click(screen.getByRole('button', { name: 'Confirm' }));
  expect(close).toHaveBeenCalledOnce();
  expect(client.remove).not.toHaveBeenCalled();
});

it('invalidates an earlier delete when Files becomes inactive and reopens', async () => {
  const { client, update } = fixture();
  fireEvent.click(await screen.findByRole('button', { name: file.name }));
  fireEvent.click(await screen.findByRole('button', { name: 'Delete file' }));
  update(false, false);
  update(false);
  await screen.findByRole('button', { name: file.name });
  expect(screen.queryByRole('button', { name: 'Confirm' })).not.toBeInTheDocument();
  expect(client.remove).not.toHaveBeenCalled();
});

it('withdraws a pending delete when a refresh reports access denial', async () => {
  const { client } = fixture();
  fireEvent.click(await screen.findByRole('button', { name: file.name }));
  fireEvent.click(await screen.findByRole('button', { name: 'Delete file' }));
  vi.mocked(client.list).mockRejectedValueOnce(new AgentFileError('Access removed.', 403));
  fireEvent.click(screen.getByRole('button', { name: 'Refresh files' }));
  await screen.findByText('Access unavailable');
  expect(screen.queryByRole('button', { name: 'Confirm' })).not.toBeInTheDocument();
  expect(client.remove).not.toHaveBeenCalled();
});
