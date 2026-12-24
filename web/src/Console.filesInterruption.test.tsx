import { ApiError } from '@cma/client';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeAll, expect, it, vi } from 'vitest';
import { AgentFileError, fileBase64, type AgentFilesClient } from './api/agentFiles';
import { AuthContextProvider } from './auth/context';
import { tabCleanup } from './tabCleanup';
import { useAuthenticatedSubject } from './auth/identity';
import type { AuthProvider, AuthState } from './auth/types';
import { QueryIdentityProvider, ReadRuntimeProvider } from './data/QueryIdentityProvider';
import { FileSaveProvider } from './data/agentFiles/save';
import { bindAuthRuntime, createReadRuntime } from './data/readRuntime';
import { deferred } from './data/testing/deferred.test-support';
import { consoleDraftFixture } from './test/consoleDraft.fixture';
import { returnToVisiblePage } from './test/foreground';
import { prepareAgentRoute } from './test/renderAgentRoute';
import { ToastRegion } from './ui/ToastRegion';

beforeAll(prepareAgentRoute);

it.each([
  { sharing: 'personal', outcome: 'renewed' },
  { sharing: 'personal', outcome: 'withdrawn' },
  { sharing: 'shared', outcome: 'renewed' },
  { sharing: 'shared', outcome: 'withdrawn' },
  { sharing: 'shared', outcome: 'withdrawing file access' },
  { sharing: 'shared', outcome: 'downgraded to read only' },
  { sharing: 'shared', outcome: 'read allowed after the write is refused' },
  { sharing: 'shared', outcome: 'read refused after the write is refused' },
  { sharing: 'shared', outcome: 'replaced by another account' },
] as const)(
  'holds an admitted Files save until $sharing Agent access is $outcome',
  async ({ sharing, outcome }) => {
    const actor = userEvent.setup();
    const id = 'agt_1';
    const filename = 'draft.txt';
    const receipt = deferred<void>();
    const write = vi.fn<AgentFilesClient['write']>(async (_agent, { path }, options) => {
      await receipt.promise;
      options?.signal?.throwIfAborted();
      return { path, size_bytes: 10, sha256: 'b'.repeat(64) };
    });
    const list = vi.fn<AgentFilesClient['list']>(async () => [
      { path: filename, name: filename, kind: 'file', size_bytes: 5, hidden: false },
    ]);
    const original = {
      path: filename,
      size_bytes: 5,
      sha256: 'a'.repeat(64),
      content_base64: fileBase64(new TextEncoder().encode('hello')),
    };
    const read = vi.fn<AgentFilesClient['read']>().mockResolvedValue(original);
    const f = consoleDraftFixture({
      files: {
        list,
        read,
        download: vi.fn(),
        write,
        remove: vi.fn(),
      },
    });
    if (sharing === 'shared') await f.share(id);
    const originalProof = f.readProof.getMockImplementation();
    if (!originalProof) throw new Error('Missing access fixture');
    const admitted = await originalProof('agent', id);
    const grant = {
      ...admitted,
      capabilities:
        sharing === 'shared'
          ? [...admitted.capabilities, 'view_files', 'operate_agent']
          : admitted.capabilities,
    };
    f.readProof.mockImplementation((...args) =>
      args[0] === 'agent' && args[1] === id ? Promise.resolve(grant) : originalProof(...args),
    );
    const identity: AuthState = {
      status: 'authenticated',
      user: { id: 'owner', handle: 'Owner', visitor: false, capabilities: ['use_own_sandboxes'] },
    };
    const renewal = deferred<AuthState>();
    const current = vi
      .fn<AuthProvider['current']>()
      .mockResolvedValueOnce(identity)
      .mockReturnValueOnce(renewal.promise)
      .mockResolvedValue(identity);
    const provider = { current, signIn: vi.fn(), signOut: vi.fn() };
    const runtime = createReadRuntime();
    bindAuthRuntime(provider, runtime);
    function AccountConsole() {
      const subject = useAuthenticatedSubject();
      return subject ? f.show(subject, id) : null;
    }
    render(
      <ReadRuntimeProvider runtime={runtime}>
        <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
          <QueryIdentityProvider epoch={0}>
            <FileSaveProvider client={f.client.files}>
              <AccountConsole />
              <ToastRegion />
            </FileSaveProvider>
          </QueryIdentityProvider>
        </AuthContextProvider>
      </ReadRuntimeProvider>,
    );
    await actor.click(await screen.findByRole('button', { name: 'Show Agent files' }));
    await actor.click(await screen.findByRole('button', { name: filename }));
    const editor = await screen.findByRole('textbox', { name: `Contents of ${filename}` });
    fireEvent.change(editor, { target: { value: 'saved edit' } });
    await actor.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(write).toHaveBeenCalledOnce());
    const signal = write.mock.calls[0]?.[2]?.signal;
    const listsBeforeRenewal = list.mock.calls.length;
    const reloadBlocked = () => !fireEvent(window, new Event('beforeunload', { cancelable: true }));

    const proof = deferred<typeof grant>();
    const readAccess = vi.fn(() => proof.promise);
    f.readProof.mockImplementation((...args) =>
      args[0] === 'agent' && args[1] === id ? readAccess() : originalProof(...args),
    );
    await returnToVisiblePage();
    await waitFor(() => expect(current).toHaveBeenCalledTimes(2));
    expect(screen.queryByRole('complementary', { name: 'Agent computer' })).toBeNull();
    expect(signal?.aborted).toBe(false);
    expect(reloadBlocked()).toBe(true);
    if (outcome === 'replaced by another account') {
      await act(async () =>
        renewal.resolve({ ...identity, user: { ...identity.user, id: 'other-account' } }),
      );
      await waitFor(() => expect(signal?.aborted).toBe(true));
      await act(async () => {
        receipt.resolve();
        proof.resolve(grant);
      });
      expect(editor).not.toBeInTheDocument();
      expect(screen.queryByText('File saved.')).toBeNull();
      expect(reloadBlocked()).toBe(false);
      return;
    }
    await act(async () => renewal.resolve(identity));
    await waitFor(() => expect(readAccess).toHaveBeenCalled());
    expect(screen.queryByRole('complementary', { name: 'Agent computer' })).toBeNull();
    expect(signal?.aborted).toBe(false);
    expect(reloadBlocked()).toBe(true);
    expect(list).toHaveBeenCalledTimes(listsBeforeRenewal);

    if (
      outcome === 'read allowed after the write is refused' ||
      outcome === 'read refused after the write is refused'
    ) {
      const verification = deferred<typeof original>();
      read.mockReturnValueOnce(verification.promise);
      await act(async () =>
        receipt.reject(new AgentFileError('Could not edit the file.', 403, 'resource_forbidden')),
      );
      expect(reloadBlocked()).toBe(true);
      expect(read).toHaveBeenCalledOnce();
      expect(screen.queryByRole('textbox', { name: `Contents of ${filename}` })).toBeNull();
      await act(async () =>
        proof.resolve({ ...grant, capabilities: ['view_details', 'view_history', 'view_files'] }),
      );
      await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
      expect(reloadBlocked()).toBe(true);
      expect(screen.queryByRole('textbox', { name: `Contents of ${filename}` })).toBeNull();

      if (outcome === 'read allowed after the write is refused') {
        await act(async () => verification.resolve(original));
        const draft = await screen.findByRole('textbox', { name: `Contents of ${filename}` });
        expect(draft).toHaveValue('saved edit');
        expect(draft).toHaveAttribute('readonly');
        expect(reloadBlocked()).toBe(true);
      } else {
        await act(async () =>
          verification.reject(
            new AgentFileError('Could not read the file.', 403, 'resource_forbidden'),
          ),
        );
        expect(screen.queryByRole('textbox', { name: `Contents of ${filename}` })).toBeNull();
        expect(reloadBlocked()).toBe(false);
      }
      return;
    }
    if (outcome !== 'renewed') {
      await act(async () => {
        if (outcome === 'withdrawn') proof.reject(new ApiError(403, 'Access withdrawn'));
        else {
          const capabilities = ['view_details', 'view_history'];
          if (outcome === 'downgraded to read only') capabilities.push('view_files');
          proof.resolve({ ...grant, capabilities });
        }
      });
      await waitFor(() => expect(signal?.aborted).toBe(true));
      await act(async () => receipt.resolve());
      if (outcome === 'downgraded to read only') {
        const draft = await screen.findByRole('textbox', { name: `Contents of ${filename}` });
        expect(draft).toHaveValue('saved edit');
        expect(draft).toHaveAttribute('readonly');
        expect(reloadBlocked()).toBe(true);
      } else {
        expect(editor).not.toBeInTheDocument();
        expect(reloadBlocked()).toBe(false);
      }
      expect(screen.queryByText('File saved.')).toBeNull();
      return;
    }

    await act(async () => receipt.resolve());
    expect(signal?.aborted).toBe(false);
    expect(reloadBlocked()).toBe(false);
    expect(list).toHaveBeenCalledTimes(listsBeforeRenewal);
    await act(async () => proof.resolve(grant));
    const notifications = await screen.findByRole('list', { name: 'Current notifications' });
    expect(await within(notifications).findByText('File saved.')).toBeVisible();
    expect(await screen.findByRole('textbox', { name: `Contents of ${filename}` })).toHaveValue(
      'saved edit',
    );
    expect(write).toHaveBeenCalledOnce();
  },
);

it('keeps one dismissible Console notice for a Reader download interrupted by renewed access', async () => {
  const actor = userEvent.setup();
  const id = 'agt_shared';
  const filename = 'reader.txt';
  const request = deferred<Blob>();
  const aborted = vi.fn();
  const download = vi.fn<AgentFilesClient['download']>(async (_agent, _path, options) => {
    options?.signal?.addEventListener('abort', aborted, { once: true });
    return request.promise;
  });
  const write = vi.fn<AgentFilesClient['write']>();
  const remove = vi.fn<AgentFilesClient['remove']>();
  const f = consoleDraftFixture({
    files: {
      list: async () => [
        { path: filename, name: filename, kind: 'file', size_bytes: 5, hidden: false },
      ],
      read: async () => ({
        path: filename,
        size_bytes: 5,
        sha256: 'a'.repeat(64),
        content_base64: fileBase64(new TextEncoder().encode('hello')),
      }),
      download,
      write,
      remove,
    },
  });
  await f.share(id);
  let unavailable = false;
  const originalProof = f.readProof.getMockImplementation();
  if (!originalProof) throw new Error('Missing access fixture');
  f.readProof.mockImplementation(async (...args) => {
    if (unavailable && args[1] === id) throw new ApiError(503, 'Private upstream message');
    const proof = await originalProof(...args);
    return { ...proof, capabilities: [...proof.capabilities, 'view_files'] };
  });
  const identity: AuthState = {
    status: 'authenticated',
    user: { id: 'reader', handle: 'Reader', visitor: false, capabilities: [] },
  };
  const renewal = deferred<AuthState>();
  const current = vi.fn<AuthProvider['current']>().mockResolvedValueOnce(identity);
  current.mockReturnValueOnce(renewal.promise).mockResolvedValue(identity);
  const provider = { current, signIn: vi.fn(), signOut: vi.fn() };
  const runtime = createReadRuntime();
  bindAuthRuntime(provider, runtime);
  render(
    <ReadRuntimeProvider runtime={runtime}>
      <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
        <QueryIdentityProvider epoch={0}>
          {f.show('reader', id)}
          <ToastRegion />
        </QueryIdentityProvider>
      </AuthContextProvider>
    </ReadRuntimeProvider>,
  );
  await actor.click(await screen.findByRole('button', { name: 'Show Agent files' }));
  expect(await screen.findByRole('tab', { name: 'Files', selected: true })).toBeVisible();
  await actor.click(await screen.findByRole('button', { name: filename }));
  expect(await screen.findByRole('textbox', { name: `Contents of ${filename}` })).toHaveValue(
    'hello',
  );
  await actor.click(screen.getByRole('button', { name: 'Download file' }));
  expect(download).toHaveBeenCalledOnce();

  unavailable = true;
  await returnToVisiblePage();
  await waitFor(() => expect(current).toHaveBeenCalledTimes(2));
  expect(aborted).toHaveBeenCalledOnce();
  const message = 'Download was interrupted. Try downloading the file again.';
  expect(screen.queryByText(message)).not.toBeInTheDocument();
  expect(screen.queryByRole('complementary', { name: 'Agent computer' })).not.toBeInTheDocument();
  await act(async () => renewal.resolve(identity));
  await screen.findByRole('heading', { name: 'Agent unavailable' });
  const main = within(screen.getByRole('main'));
  expect(await main.findByText(message)).toBeVisible();
  expect(main.getAllByText(message)).toHaveLength(1);
  expect(screen.queryByText('Private upstream message')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Download file' })).not.toBeInTheDocument();
  unavailable = false;
  await actor.click(screen.getByRole('button', { name: 'Try again' }));
  expect(await screen.findByRole('tab', { name: 'Files', selected: true })).toBeVisible();
  const dismiss = main.getByRole('button', { name: 'Dismiss' });
  expect(dismiss).toBeEnabled();
  dismiss.focus();
  await actor.keyboard('{Enter}');
  await returnToVisiblePage();
  await waitFor(() => expect(current).toHaveBeenCalledTimes(3));
  await act(async () => request.resolve(new Blob(['hello'])));
  expect(main.queryByText(message)).not.toBeInTheDocument();
  expect(download).toHaveBeenCalledOnce();
  expect(write).not.toHaveBeenCalled();
  expect(remove).not.toHaveBeenCalled();
});
