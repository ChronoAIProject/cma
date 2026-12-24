import { act, fireEvent, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../../api/context';
import { unavailableClient } from '../../api/client';
import { AgentFileError, fileBase64, type AgentFilesClient } from '../../api/agentFiles';
import { AgentSidePanel } from '../AgentSidePanel';
import { available, environment } from '../AgentSidePanel.availability.fixture';
import { deferred } from '../../data/testing/deferred.test-support';
import {
  FileSaveProvider,
  fileSaveConflict,
  unconfirmedFileSave,
} from '../../data/agentFiles/save';
import { ToastRegion } from '../../ui/ToastRegion';
import { requestNavigation } from '../../routing/navigationGuard';
import { renderInRouter as render } from '../../test/router';

function fixture(fileEnvironment?: AgentFilesClient['environment']) {
  const files: AgentFilesClient = {
    environment: fileEnvironment,
    list: vi.fn(async () => [
      { path: 'draft.txt', name: 'draft.txt', kind: 'file' as const, size_bytes: 5, hidden: false },
    ]),
    read: vi.fn(async () => ({
      path: 'draft.txt',
      size_bytes: 5,
      sha256: 'a'.repeat(64),
      content_base64: fileBase64(new TextEncoder().encode('hello')),
    })),
    write: vi.fn(),
    remove: vi.fn(),
    download: vi.fn(),
  };
  const client = { ...unavailableClient, files };
  const view = (active = true, agentId = 'agent-one') => (
    <CmaClientProvider client={client}>
      <FileSaveProvider client={files}>
        <ToastRegion />
        <AgentSidePanel
          agentId={agentId}
          shared={false}
          panel={active ? 'files' : undefined}
          onClose={vi.fn()}
          onAccessChanged={vi.fn()}
        />
      </FileSaveProvider>
    </CmaClientProvider>
  );
  return { files, view, ...render(view()) };
}

it('removes previews and cancels requests immediately when the panel becomes inactive', async () => {
  const { files, view, rerender } = fixture();
  let readSignal: AbortSignal | undefined;
  vi.mocked(files.read).mockImplementation((_id, _path, options) => {
    readSignal = options?.signal;
    return new Promise(() => {});
  });
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  expect(readSignal?.aborted).toBe(false);
  rerender(view(false));
  expect(screen.queryByRole('complementary', { name: 'Agent computer' })).not.toBeInTheDocument();
  expect(readSignal?.aborted).toBe(true);
});

it('finishes an admitted save when the computer closes for a deliverable preview', async () => {
  const { files, view, rerender } = fixture();
  const receipt = deferred<void>();
  const commit = vi.fn();
  const write = vi.mocked(files.write).mockImplementation(async (_agent, { path }, options) => {
    await receipt.promise;
    options?.signal?.throwIfAborted();
    commit();
    return { path, size_bytes: 10, sha256: 'b'.repeat(64) };
  });
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  const editor = await screen.findByRole('textbox', { name: 'Contents of draft.txt' });
  fireEvent.change(editor, { target: { value: 'saved edit' } });
  await userEvent.click(screen.getByRole('button', { name: 'Save' }));
  expect(write).toHaveBeenCalledTimes(1);

  rerender(view(false));
  expect(screen.queryByRole('complementary', { name: 'Agent computer' })).not.toBeInTheDocument();
  await act(async () => receipt.resolve());
  expect(commit).toHaveBeenCalledTimes(1);
  expect(editor).toBeInTheDocument();

  rerender(view());
  const notifications = await screen.findByRole('list', { name: 'Current notifications' });
  expect(await within(notifications).findByText('File saved.')).toBeVisible();
  expect(screen.getByRole('textbox', { name: 'Contents of draft.txt' })).toBe(editor);
  expect(editor).toHaveValue('saved edit');
  expect(write).toHaveBeenCalledTimes(1);
});

it('keeps a pending save alive while the reopened computer checks file access', async () => {
  const allowed = { ...environment, agent_id: 'agent-one', files: available };
  const recheck = deferred<typeof allowed>();
  let reopening = false;
  const check = vi.fn(async () => (reopening ? recheck.promise : allowed));
  const { files, view, rerender } = fixture(check);
  const receipt = deferred<void>();
  const write = vi.mocked(files.write).mockImplementation(async (_agent, { path }, options) => {
    await receipt.promise;
    options?.signal?.throwIfAborted();
    return { path, size_bytes: 10, sha256: 'b'.repeat(64) };
  });
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  fireEvent.change(await screen.findByRole('textbox', { name: 'Contents of draft.txt' }), {
    target: { value: 'saved edit' },
  });
  await userEvent.click(screen.getByRole('button', { name: 'Save' }));
  const signal = write.mock.calls[0]?.[2]?.signal;
  rerender(view(false));
  reopening = true;
  check.mockClear();
  rerender(view());
  await vi.waitFor(() => expect(check).toHaveBeenCalled());
  expect(screen.queryByRole('textbox', { name: 'Contents of draft.txt' })).toBeNull();
  expect(signal?.aborted).toBe(false);
  await act(async () => receipt.resolve());
  await act(async () => recheck.resolve(allowed));
  const notifications = await screen.findByRole('list', { name: 'Current notifications' });
  expect(await within(notifications).findByText('File saved.')).toBeVisible();
  expect(screen.getByRole('textbox', { name: 'Contents of draft.txt' })).toHaveValue('saved edit');
  expect(write).toHaveBeenCalledOnce();
});

it('guards reload and navigation while a closed Files save is pending or fails', async () => {
  const { files, view, rerender } = fixture();
  const receipt = deferred<Awaited<ReturnType<AgentFilesClient['write']>>>();
  vi.mocked(files.write).mockReturnValue(receipt.promise);
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  fireEvent.change(await screen.findByRole('textbox', { name: 'Contents of draft.txt' }), {
    target: { value: 'unsaved edit' },
  });
  await userEvent.click(screen.getByRole('button', { name: 'Save' }));
  rerender(view(false));
  const reloadBlocked = () => !fireEvent(window, new Event('beforeunload', { cancelable: true }));
  const proceed = vi.fn();
  const leave = () =>
    act(() => requestNavigation({ url: '/agents/agent-two', state: null }, proceed));
  expect(reloadBlocked()).toBe(true);
  leave();
  expect(
    await screen.findByRole('dialog', { name: 'Leave before confirming the save?' }),
  ).toBeVisible();
  await userEvent.click(await screen.findByRole('button', { name: 'Stay' }));
  expect(proceed).not.toHaveBeenCalled();

  await act(async () => receipt.reject(new Error('Write failed')));
  expect(reloadBlocked()).toBe(true);
  leave();
  expect(await screen.findByRole('dialog', { name: 'Leave without saving?' })).toBeVisible();
  await userEvent.click(await screen.findByRole('button', { name: 'Stay' }));
  expect(proceed).not.toHaveBeenCalled();
  rerender(view());
  expect(await screen.findByRole('textbox', { name: 'Contents of draft.txt' })).toHaveValue(
    'unsaved edit',
  );
});

it('ends the save warning on receipt and discards a listing superseded by a delete', async () => {
  const { files } = fixture();
  const receipt = deferred<Awaited<ReturnType<AgentFilesClient['write']>>>();
  const listing = deferred<Awaited<ReturnType<AgentFilesClient['list']>>>();
  vi.mocked(files.write).mockReturnValue(receipt.promise);
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  fireEvent.change(await screen.findByRole('textbox', { name: 'Contents of draft.txt' }), {
    target: { value: 'saved edit' },
  });
  await userEvent.click(screen.getByRole('button', { name: 'Save' }));
  const reloadBlocked = () => !fireEvent(window, new Event('beforeunload', { cancelable: true }));
  expect(reloadBlocked()).toBe(true);
  const listCount = vi.mocked(files.list).mock.calls.length;
  vi.mocked(files.list).mockReturnValueOnce(listing.promise).mockResolvedValueOnce([]);
  await act(async () =>
    receipt.resolve({ path: 'draft.txt', size_bytes: 10, sha256: 'b'.repeat(64) }),
  );
  expect(await screen.findByText('File saved.')).toBeVisible();
  expect(files.list).toHaveBeenCalledTimes(listCount + 1);
  expect(reloadBlocked()).toBe(false);
  const proceed = vi.fn();
  act(() => requestNavigation({ url: '/agents/agent-two', state: null }, proceed));
  expect(proceed).toHaveBeenCalledOnce();
  expect(screen.queryByRole('dialog')).toBeNull();
  await userEvent.click(screen.getByRole('button', { name: 'Delete file' }));
  await userEvent.click(screen.getByRole('button', { name: 'Confirm' }));
  await screen.findByText('Deleted.');
  await vi.waitFor(() => {
    expect(files.remove).toHaveBeenCalledOnce();
    expect(files.list).toHaveBeenCalledTimes(listCount + 2);
    expect(screen.queryByRole('button', { name: 'draft.txt' })).toBeNull();
  });
  await act(async () =>
    listing.resolve([
      { path: 'draft.txt', name: 'draft.txt', kind: 'file', size_bytes: 10, hidden: false },
    ]),
  );
  expect(screen.queryByRole('button', { name: 'draft.txt' })).toBeNull();
});

it.each([
  [404, 'file_not_found'],
  [409, 'file_conflict'],
  [413, 'file_too_large'],
  [429, 'rate_limited'],
  [503, 'file_unavailable'],
] as const)('keeps the draft and leave warning after a save returns %i', async (status, code) => {
  const { files } = fixture();
  const problem = 'The file could not be saved.';
  const write = vi
    .mocked(files.write)
    .mockRejectedValueOnce(new AgentFileError(problem, status, code));
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  const draft = await screen.findByRole('textbox', { name: 'Contents of draft.txt' });
  fireEvent.change(draft, { target: { value: 'unsaved edit' } });
  await userEvent.click(screen.getByRole('button', { name: 'Save' }));
  const feedback =
    status === 409 ? fileSaveConflict : status >= 500 ? unconfirmedFileSave : problem;
  await screen.findByText(feedback, { exact: true });
  expect(draft).toHaveValue('unsaved edit');
  expect(fireEvent(window, new Event('beforeunload', { cancelable: true }))).toBe(false);
  expect(write).toHaveBeenCalledOnce();
});

it('cancels an admitted save when the renewed runtime explicitly removes write access', async () => {
  const allowed = { ...environment, agent_id: 'agent-one', files: available };
  const check = vi.fn(async () => allowed);
  const { files, view, rerender } = fixture(check);
  const receipt = deferred<Awaited<ReturnType<AgentFilesClient['write']>>>();
  const write = vi.mocked(files.write).mockReturnValue(receipt.promise);
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  const editor = await screen.findByRole('textbox', { name: 'Contents of draft.txt' });
  fireEvent.change(editor, { target: { value: 'saved edit' } });
  await userEvent.click(screen.getByRole('button', { name: 'Save' }));
  const signal = write.mock.calls[0]?.[2]?.signal;
  rerender(view(false));
  expect(signal?.aborted).toBe(false);
  check.mockResolvedValue({
    ...allowed,
    policy_revision: allowed.policy_revision + 1,
    files: { ...available, writable: false },
  });
  rerender(view());
  await vi.waitFor(() => expect(signal?.aborted).toBe(true));
  await act(async () =>
    receipt.resolve({ path: 'draft.txt', size_bytes: 10, sha256: 'b'.repeat(64) }),
  );
  const draft = await screen.findByRole('textbox', { name: 'Contents of draft.txt' });
  expect(draft).toHaveValue('saved edit');
  expect(draft).toHaveAttribute('readonly');
  expect(screen.queryByText('File saved.')).toBeNull();
});

it('keeps a hidden save on its original Agent when the selected Agent changes', async () => {
  const { files, view, rerender } = fixture();
  const receipt = deferred<void>();
  const write = vi.mocked(files.write).mockImplementation(async (_agent, { path }, options) => {
    await receipt.promise;
    options?.signal?.throwIfAborted();
    return { path, size_bytes: 10, sha256: 'b'.repeat(64) };
  });
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  fireEvent.change(await screen.findByRole('textbox', { name: 'Contents of draft.txt' }), {
    target: { value: 'saved edit' },
  });
  await userEvent.click(screen.getByRole('button', { name: 'Save' }));
  const signal = write.mock.calls[0]?.[2]?.signal;

  rerender(view(false));
  expect(signal?.aborted).toBe(false);
  rerender(view(false, 'agent-two'));
  expect(signal?.aborted).toBe(false);
  expect(screen.queryByRole('textbox', { name: 'Contents of draft.txt', hidden: true })).toBeNull();
  await act(async () => receipt.resolve());
  const notifications = await screen.findByRole('list', { name: 'Current notifications' });
  expect(await within(notifications).findByText('File saved.')).toBeVisible();
  expect(write).toHaveBeenCalledTimes(1);
  expect(write.mock.calls[0]?.[0]).toBe('agent-one');
});

it('clears old previews and cancels requests immediately when the Agent changes', async () => {
  const { files, view, rerender } = fixture();
  let readSignal: AbortSignal | undefined;
  vi.mocked(files.read).mockImplementation((_id, _path, options) => {
    readSignal = options?.signal;
    return new Promise(() => {});
  });
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  rerender(view(true, 'agent-two'));
  expect(readSignal?.aborted).toBe(true);
  expect(screen.queryByRole('textbox', { name: 'Contents of draft.txt' })).toBeNull();
  await screen.findByRole('button', { name: 'draft.txt' });
  expect(files.list).toHaveBeenLastCalledWith('agent-two', '', expect.any(Object));
});
