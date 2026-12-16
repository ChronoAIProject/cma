import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeAll, expect, it, vi } from 'vitest';
import type { ReactNode } from 'react';
import { AgentFileError, type AgentFilesClient } from './api/agentFiles';
import { FileSaveProvider, fileSaveConflict, unconfirmedFileSave } from './data/agentFiles/save';
import { deferred } from './data/testing/deferred.test-support';
import { consoleDraftFixture } from './test/consoleDraft.fixture';
import { prepareAgentRoute } from './test/renderAgentRoute';
import { ToastRegion } from './ui/ToastRegion';

beforeAll(prepareAgentRoute);

async function startSave() {
  const receipt = deferred<Awaited<ReturnType<AgentFilesClient['write']>>>();
  const write = vi.fn<AgentFilesClient['write']>().mockReturnValueOnce(receipt.promise);
  const file = {
    path: 'outline.md',
    name: 'outline.md',
    kind: 'file' as const,
    size_bytes: 5,
    hidden: false,
  };
  const user = userEvent.setup();
  const fixture = consoleDraftFixture({
    files: {
      list: async () => [file],
      read: async () => ({
        path: file.path,
        size_bytes: 5,
        sha256: 'a'.repeat(64),
        content_base64: btoa('hello'),
      }),
      write,
      download: vi.fn(),
      remove: vi.fn(),
    },
  });
  function SaveOwner({ children }: { readonly children: ReactNode }) {
    return (
      <FileSaveProvider client={fixture.client.files}>
        {children}
        <ToastRegion />
      </FileSaveProvider>
    );
  }
  const view = render(fixture.show(), { wrapper: SaveOwner });
  await user.click(await screen.findByRole('button', { name: 'Show Agent files' }));
  await user.click(await screen.findByRole('button', { name: file.name }));
  const editorName = `Contents of ${file.name}`;
  fireEvent.change(await screen.findByRole('textbox', { name: editorName }), {
    target: { value: 'Keep this edit.' },
  });
  await user.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(write).toHaveBeenCalledOnce());
  const closeComputer = () => user.click(screen.getByRole('button', { name: 'Close computer' }));
  return { receipt, write, fixture, view, user, editorName, closeComputer };
}

it.each([
  [409, 'Save failed. File changed.'],
  [503, 'Save failed. Service unavailable.'],
] as const)(
  'returns to the retained draft after a hidden %i save failure',
  async (status, copy) => {
    const { receipt, write, user, editorName, closeComputer } = await startSave();
    await closeComputer();
    expect(screen.queryByRole('button', { name: 'Open draft' })).toBeNull();
    await act(async () =>
      receipt.reject(
        new AgentFileError(
          'Could not save the file.',
          status,
          status === 409 ? 'file_conflict' : undefined,
        ),
      ),
    );
    const main = within(screen.getByRole('main'));
    const notice = await main.findByText(copy, { exact: true });
    expect(notice).toHaveAttribute('role', 'alert');
    expect(screen.queryByText(status === 409 ? fileSaveConflict : unconfirmedFileSave)).toBeNull();
    const reopen = main.getByRole('button', { name: 'Open draft' });
    const composer = main.getByRole('form', { name: 'Message Agent' });
    expect(
      reopen.compareDocumentPosition(composer) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();

    await user.click(reopen);
    const draft = await screen.findByRole('textbox', { name: editorName });
    expect(draft).toHaveValue('Keep this edit.');
    await waitFor(() => expect(draft).toHaveFocus());
    await closeComputer();
    await waitFor(() => expect(reopen).toHaveFocus());
    await user.click(reopen);
    write.mockResolvedValueOnce({ path: 'outline.md', sha256: 'b'.repeat(64), size_bytes: 15 });
    await user.click(await screen.findByRole('button', { name: 'Save' }));
    await screen.findByText('File saved.');
    expect(main.queryByText(copy)).toBeNull();
    expect(write).toHaveBeenCalledTimes(2);
  },
);

it('reports a visible save failure only in Files', async () => {
  const { receipt } = await startSave();
  await act(async () =>
    receipt.reject(new AgentFileError('Could not save the file.', 409, 'file_conflict')),
  );
  expect(await screen.findByText(fileSaveConflict)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Open draft' })).toBeNull();
});

it('clears the recovery action when the account changes', async () => {
  const { receipt, fixture, view, closeComputer } = await startSave();
  await closeComputer();
  await act(async () => receipt.reject(new AgentFileError('Could not save the file.', 409)));
  await screen.findByRole('button', { name: 'Open draft' });
  view.rerender(fixture.show('another-account'));
  expect(screen.queryByRole('button', { name: 'Open draft' })).toBeNull();
  expect(screen.queryByText('Save failed. File changed.')).toBeNull();
});
