import type { EnvironmentFeature } from '@cma/client';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AgentFileError, fileBase64, type AgentFilesClient } from '../../api/agentFiles';
import { unavailableClient } from '../../api/client';
import { QueryAuthorityEpoch, QueryIdentityReady } from '../../data/queryIdentity';
import { FileSaveProvider } from '../../data/agentFiles/save';
import { CmaClientProvider } from '../../api/context';
import { deferred } from '../../data/testing/deferred.test-support';
import { renderWithQueryClient } from '../../test/query';
import { ToastRegion } from '../../ui/ToastRegion';
import { AgentSidePanel, type AgentPanel } from '../AgentSidePanel';
import { available, environment } from '../AgentSidePanel.availability.fixture';
import type { SandboxResourceAvailability } from '../sandboxInput';

const file = {
  path: 'notes.txt',
  name: 'notes.txt',
  kind: 'file',
  size_bytes: 8,
  hidden: false,
} as const;
const digest = 'a'.repeat(64);
const savedDigest = 'b'.repeat(64);
const checking: SandboxResourceAvailability = {
  state: 'checking',
  notice: 'Checking Sandbox resources.',
};
const encode = (text: string) => fileBase64(new TextEncoder().encode(text));
const content = (text: string, sha256: string, path: string = file.path) => ({
  path,
  sha256,
  size_bytes: text.length,
  content_base64: encode(text),
});
const editor = () => screen.findByRole('textbox', { name: 'Contents of notes.txt' });
const save = () => screen.getByRole('button', { name: /^Save$/ });
const select = async () =>
  userEvent.click(await screen.findByRole('button', { name: 'notes.txt' }));

async function fixture(
  availability?: SandboxResourceAvailability,
  readEnvironment?: AgentFilesClient['environment'],
) {
  const pending = deferred<Awaited<ReturnType<AgentFilesClient['write']>>>();
  const read = vi.fn<AgentFilesClient['read']>(async () => content('original', digest));
  const list = vi.fn<AgentFilesClient['list']>(async () => [file]);
  const write = vi.fn<AgentFilesClient['write']>(() => pending.promise);
  const remove = vi.fn<AgentFilesClient['remove']>(async () => {});
  const files: AgentFilesClient = {
    environment: readEnvironment,
    list,
    read,
    write,
    remove,
    download: vi.fn(),
  };
  const client = { ...unavailableClient, files };
  const view = (
    panel: AgentPanel | 'home',
    viewerId = 'owner',
    epoch = 0,
    ready = true,
    resourceAvailability = availability,
  ) => (
    <CmaClientProvider client={client}>
      <ToastRegion />
      <QueryAuthorityEpoch value={epoch}>
        <QueryIdentityReady value={ready}>
          <FileSaveProvider client={files}>
            {panel === 'home' ? (
              <main>Home</main>
            ) : (
              <AgentSidePanel
                agentId="agent-one"
                viewerId={viewerId}
                shared={false}
                panel={panel}
                resourceAvailability={resourceAvailability}
                onClose={() => {}}
                onAccessChanged={() => {}}
              />
            )}
          </FileSaveProvider>
        </QueryIdentityReady>
      </QueryAuthorityEpoch>
    </CmaClientProvider>
  );
  const { rerender } = renderWithQueryClient(view('files'));
  await select();
  fireEvent.change(await editor(), { target: { value: 'edited' } });
  fireEvent.click(save());
  await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
  return {
    pending,
    write,
    read,
    list,
    remove,
    show: (...args: Parameters<typeof view>) => rerender(view(...args)),
  };
}

const receipt = { path: file.path, size_bytes: 6, sha256: savedDigest };

it('keeps a held save and the same inactive editor through close and settlement', async () => {
  const { show, write, list, pending } = await fixture();
  const original = await editor();
  const reads = list.mock.calls.length;
  show(undefined);
  expect(write.mock.calls[0]?.[2]?.signal?.aborted).toBe(false);
  expect(original).toBeInTheDocument();
  expect(screen.queryByRole('textbox', { name: 'Contents of notes.txt' })).toBeNull();
  await act(async () => pending.resolve(receipt));
  expect(original).toBeInTheDocument();
  expect(list).toHaveBeenCalledTimes(reads);
  show('files');
  expect(await editor()).toBe(original);
  expect(original).toHaveValue('edited');
  expect(save()).toBeDisabled();
});

it('keeps the saved editor through an access recheck during reopen', async () => {
  const { show, pending, write } = await fixture();
  const original = await editor();
  show(undefined);
  await act(async () => pending.resolve(receipt));

  show('files');
  expect(await editor()).toBe(original);
  show('files', 'owner', 0, false);
  expect(original).toBeInTheDocument();
  expect(screen.queryByRole('textbox', { name: 'Contents of notes.txt' })).toBeNull();

  show('files');
  expect(await editor()).toBe(original);
  expect(original).toHaveValue('edited');
  expect(save()).toBeDisabled();
  expect(write).toHaveBeenCalledTimes(1);
});

it('joins the admitted save on a same-editor remount and reports completion on Home', async () => {
  const { show, pending, write, read } = await fixture();
  show('home');
  expect(write.mock.calls[0]?.[2]?.signal?.aborted).toBe(false);
  show('files');
  await select();
  expect(screen.getByRole('button', { name: 'Saving…' })).toBeDisabled();
  expect(write).toHaveBeenCalledTimes(1);
  show('home');
  read.mockResolvedValue(content('edited', savedDigest));
  await act(async () => pending.resolve(receipt));
  await screen.findByText('File saved.', { selector: 'li *' });
  show('files');
  await select();
  expect(await editor()).toHaveValue('edited');
});

it.each(['close', 'home'] as const)(
  'reports a refusal after %s and retains the submitted draft',
  async (where) => {
    const { show, pending, write } = await fixture();
    show(where === 'home' ? 'home' : undefined);
    await act(async () =>
      pending.reject(
        new AgentFileError('Permission temporarily unavailable.', 409, 'file_runtime_not_ready'),
      ),
    );
    await screen.findByText(/file.*sav|runtime/i, { selector: 'li *' });
    show('files');
    if (where === 'home') await select();
    expect(await editor()).toHaveValue('edited');
    expect(write).toHaveBeenCalledTimes(1);
  },
);

it.each([
  ['submitted', 'edited', savedDigest],
  ['original', 'original', digest],
  ['third version', 'replacement', 'c'.repeat(64)],
] as const)('reconciles an uncertain save against the %s', async (mode, value, sha) => {
  const { show, pending, write, read } = await fixture();
  show('home');
  read.mockResolvedValue(content(value, sha));
  await act(async () => pending.reject(new TypeError('Synthetic transport loss')));
  await screen.findByText("We couldn't confirm the save. Check the file before trying again.", {
    selector: 'li *',
  });
  show('files');
  await select();
  expect(await editor()).toHaveValue('edited');
  await waitFor(() => expect(save().matches(':disabled')).toBe(mode === 'submitted'));
  expect(write).toHaveBeenCalledTimes(1);
});

it('retains the conflict warning across a directory refresh during an admitted save', async () => {
  const { show, pending, list, write } = await fixture();
  show(undefined);
  await act(async () =>
    pending.reject(
      new AgentFileError('The file changed; refresh before saving.', 409, 'file_conflict'),
    ),
  );
  show('files');
  expect(await editor()).toHaveValue('edited');
  await screen.findByText(/file changed/i, { selector: 'li *' });
  expect(list.mock.calls.length).toBeGreaterThan(1);
  expect(write).toHaveBeenCalledTimes(1);
});

it('keeps other mutation controls locked after returning to a pending save', async () => {
  const { show, pending, write, remove } = await fixture();
  show('home');
  show('files');
  await select();
  const current = await editor();
  fireEvent.keyDown(current, { key: 's', ctrlKey: true });
  fireEvent.click(screen.getByRole('button', { name: 'Saving…' }));
  expect(screen.getByRole('button', { name: 'Delete file' })).toBeDisabled();
  expect(write).toHaveBeenCalledTimes(1);
  expect(remove).not.toHaveBeenCalled();
  await act(async () => pending.resolve(receipt));
});

it('withdraws old editor contents on viewer change while a save is pending', async () => {
  const { show, pending, write } = await fixture();
  show('files', 'new-owner');
  expect(screen.queryByRole('textbox', { name: 'Contents of notes.txt' })).toBeNull();
  await act(async () => pending.resolve(receipt));
  expect(screen.queryByText('File saved.')).toBeNull();
  expect(write.mock.calls[0]?.[2]?.signal?.aborted).toBe(true);
});

it('switches to Screen and back after a close without losing the pending editor', async () => {
  const { show, pending, write } = await fixture();
  const original = await editor();
  show(undefined);
  show('browser');
  show('files');
  expect(write.mock.calls[0]?.[2]?.signal?.aborted).toBe(false);
  expect(await editor()).toBe(original);
  await act(async () => pending.resolve(receipt));
  await waitFor(() => expect(save()).toBeDisabled());
});

it.each(['deadline before commit', 'invalid receipt'] as const)(
  'reports uncertainty for %s and keeps the original precondition',
  async (mode) => {
    const { show, pending, write } = await fixture();
    show('home');
    await act(async () => {
      if (mode === 'deadline before commit')
        pending.reject(new DOMException('Synthetic timeout', 'TimeoutError'));
      else pending.resolve({ ...receipt, size_bytes: 5 });
    });
    await screen.findByText("We couldn't confirm the save. Check the file before trying again.", {
      selector: 'li *',
    });
    expect(screen.queryByText('File saved.')).toBeNull();
    show('files');
    await select();
    expect(await editor()).toHaveValue('edited');
    expect(save()).toBeEnabled();
    expect(write).toHaveBeenCalledTimes(1);
  },
);

it('keeps an admitted save through a same-owner check and waits to announce it', async () => {
  const { show, pending, write } = await fixture();
  show('home', 'owner', 0, false);
  await act(async () => pending.resolve(receipt));
  expect(write.mock.calls[0]?.[2]?.signal?.aborted).toBe(false);
  expect(screen.queryByText('File saved.')).toBeNull();
  show('home');
  await screen.findByText('File saved.', { selector: 'li *' });
});

it('cancels a save at an authorization epoch change while the editor is absent', async () => {
  const { show, pending, write } = await fixture();
  show('home', 'owner', 1);
  expect(write.mock.calls[0]?.[2]?.signal?.aborted).toBe(true);
  await act(async () => pending.resolve(receipt));
  expect(screen.queryByText('File saved.')).toBeNull();
});

it('clears the retained editor and leaves no recoverable submission after a denial', async () => {
  const { show, pending, write } = await fixture();
  const original = await editor();
  show(undefined);
  await act(async () => pending.reject(new AgentFileError('Synthetic private details.', 403)));
  expect(original).not.toBeInTheDocument();
  expect(screen.queryByText('Synthetic private details.')).toBeNull();
  await screen.findByText('The file could not be saved.', { selector: 'li *' });
  expect(write).toHaveBeenCalledTimes(1);
});

it('acknowledges a receipt if the restored editor already read the committed bytes', async () => {
  const { show, pending, read, write } = await fixture();
  show('home');
  read.mockResolvedValue(content('edited', savedDigest));
  show('files');
  await select();
  expect(await editor()).toHaveValue('edited');
  expect(screen.getByRole('button', { name: 'Saving…' })).toBeDisabled();
  await act(async () => pending.resolve(receipt));
  await screen.findByText('File saved.');
  expect(save()).toBeDisabled();
  expect(write).toHaveBeenCalledTimes(1);
});

it('keeps the save admitted while a returning panel checks the same Sandbox runtime', async () => {
  const live = {
    state: 'live',
    runtimeVersion: 'runtime-one',
  } satisfies SandboxResourceAvailability;
  const { show, pending, write } = await fixture(live);
  show('home');
  show('files', 'owner', 0, true, checking);
  expect(screen.queryByRole('textbox', { name: 'Contents of notes.txt' })).toBeNull();
  expect(write.mock.calls[0]?.[2]?.signal?.aborted).toBe(false);
  show('files');
  await select();
  expect(await editor()).toHaveValue('edited');
  await act(async () => pending.resolve(receipt));
  await screen.findByText('File saved.');
  expect(save()).toBeDisabled();
  expect(write).toHaveBeenCalledTimes(1);
});

it.each([
  {
    ...available,
    state: 'temporarily_unavailable',
    reason: 'observation_pending',
    writable: false,
  },
  { ...available, state: 'temporarily_unavailable', reason: 'runtime_not_ready', writable: false },
  { ...available, reason: 'authorized_mounted_home', writable: false },
] satisfies EnvironmentFeature[])(
  'keeps an admitted save when Files reports $state ($reason, writable=$writable)',
  async (outage) => {
    const current = { ...environment, agent_id: 'agent-one', files: available };
    const readEnvironment = vi.fn().mockResolvedValue(current);
    const { pending, write } = await fixture(undefined, readEnvironment);

    readEnvironment.mockResolvedValue({ ...current, files: outage });
    await act(async () => fireEvent.focus(window));
    await waitFor(() => expect(readEnvironment).toHaveBeenCalledTimes(2));
    const status =
      outage.state === 'available' ? 'View only' : 'We couldn’t check file availability.';
    expect(
      await within(screen.getByRole('tabpanel', { name: 'Files' })).findByText(status),
    ).toBeVisible();
    expect(write.mock.calls[0]?.[2]?.signal?.aborted).toBe(false);

    await act(async () => pending.resolve(receipt));
    expect(screen.queryByRole('button', { name: 'New file' })).toBeNull();
    expect(write).toHaveBeenCalledOnce();

    readEnvironment.mockResolvedValue(current);
    await act(async () => fireEvent.focus(window));
    await waitFor(() => expect(readEnvironment).toHaveBeenCalledTimes(3));
    expect(await editor()).toHaveValue('edited');
    await waitFor(() => expect(save()).toBeDisabled());
  },
);

it.each([
  {
    reason: 'access withdrawal',
    files: { ...available, state: 'forbidden', reason: 'view_files_required', writable: false },
    incarnation: 'runtime-one',
  },
  {
    reason: 'runtime replacement during an outage',
    files: {
      ...available,
      state: 'temporarily_unavailable',
      reason: 'runtime_not_ready',
      writable: false,
    },
    incarnation: 'runtime-two',
  },
] satisfies { reason: string; files: EnvironmentFeature; incarnation: string }[])(
  'cancels an admitted save after $reason',
  async ({ files, incarnation }) => {
    const current = {
      ...environment,
      agent_id: 'agent-one',
      files: available,
      runtime_incarnation: 'runtime-one',
    };
    const readEnvironment = vi.fn().mockResolvedValue(current);
    const { pending, write } = await fixture(undefined, readEnvironment);
    readEnvironment.mockResolvedValue({ ...current, files, runtime_incarnation: incarnation });
    await act(async () => fireEvent.focus(window));
    await waitFor(() => expect(write.mock.calls[0]?.[2]?.signal?.aborted).toBe(true));
    await act(async () => pending.resolve(receipt));
    expect(screen.queryByText('File saved.')).toBeNull();
  },
);

it('restores the submitted draft and original precondition when an open editor sees a conflict before the write fails', async () => {
  const { show, pending, read, write } = await fixture();
  show('home');
  read.mockResolvedValue(content('server edit', 'c'.repeat(64)));
  show('files');
  await select();
  expect(await editor()).toHaveValue('server edit');
  expect(screen.getByRole('button', { name: 'Saving…' })).toBeDisabled();

  await act(async () =>
    pending.reject(new AgentFileError('Synthetic conflict', 409, 'file_conflict')),
  );
  expect(await screen.findByText('The file changed; refresh before saving.')).toBeVisible();
  expect(await editor()).toHaveValue('edited');
  expect(save()).toBeEnabled();

  write.mockRejectedValueOnce(new AgentFileError('Synthetic conflict', 409, 'file_conflict'));
  fireEvent.click(save());
  await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
  expect(write.mock.calls[1]?.[1]).toEqual({
    path: file.path,
    content_base64: encode('edited'),
    expected_sha256: digest,
  });
});

it('recovers an uncertain submission after saving a different file in the same workspace', async () => {
  const other = { ...file, path: 'other.txt', name: 'other.txt' };
  const { show, pending, write, list, read } = await fixture();
  show('home');
  await act(async () => pending.reject(new TypeError('Synthetic transport loss')));
  list.mockResolvedValue([file, other]);
  read.mockImplementation(async (_agent, path) => content('original', digest, path));
  write.mockResolvedValueOnce({ ...receipt, path: other.path });
  show('files');
  await userEvent.click(await screen.findByRole('button', { name: other.name }));
  fireEvent.change(await screen.findByRole('textbox', { name: 'Contents of other.txt' }), {
    target: { value: 'second' },
  });
  fireEvent.click(save());
  await screen.findByText('File saved.');
  await select();
  expect(await editor()).toHaveValue('edited');
  expect(save()).toBeEnabled();
  expect(write).toHaveBeenCalledTimes(2);
});

it('announces a receipt while the returning editor is still loading', async () => {
  const { show, pending, read, write } = await fixture();
  const returningRead = deferred<Awaited<ReturnType<AgentFilesClient['read']>>>();
  show('home');
  read.mockReturnValueOnce(returningRead.promise);
  show('files');
  await select();
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  expect(screen.queryByRole('textbox', { name: 'Contents of notes.txt' })).toBeNull();
  await act(async () => pending.resolve(receipt));
  await screen.findByText('File saved.', { selector: 'li *' });
  await act(async () => returningRead.resolve(content('edited', savedDigest)));
  expect(await editor()).toHaveValue('edited');
  expect(save()).toBeDisabled();
  expect(write).toHaveBeenCalledTimes(1);
});

it.each([
  ['a pre-commit read', 'original', digest, 'edited', savedDigest],
  ['an independent edit', 'server edit', 'c'.repeat(64), 'server edit', 'c'.repeat(64)],
] as const)(
  'uses the correct save precondition after %s arrives late',
  async (_label, readText, readDigest, expectedText, expectedDigest) => {
    const { show, pending, read, write } = await fixture();
    const returningRead = deferred<Awaited<ReturnType<AgentFilesClient['read']>>>();
    show('home');
    read.mockReturnValueOnce(returningRead.promise);
    show('files');
    await select();
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    await act(async () => pending.resolve(receipt));
    await screen.findByText('File saved.', { selector: 'li *' });
    await act(async () => returningRead.resolve(content(readText, readDigest)));

    const returnedEditor = await editor();
    expect.soft(returnedEditor).toHaveValue(expectedText);
    expect(save()).toBeDisabled();
    expect(write).toHaveBeenCalledTimes(1);

    const nextText = 'next edit';
    write.mockResolvedValueOnce({
      ...receipt,
      size_bytes: nextText.length,
      sha256: 'd'.repeat(64),
    });
    fireEvent.change(returnedEditor, { target: { value: nextText } });
    fireEvent.click(save());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
    expect(write).toHaveBeenNthCalledWith(
      2,
      'agent-one',
      { path: file.path, content_base64: encode(nextText), expected_sha256: expectedDigest },
      expect.anything(),
    );
    await waitFor(() => expect(save()).toBeDisabled());
  },
);

it('reloads the server version after explicitly discarding a conflicted draft', async () => {
  const { pending, read, write } = await fixture();
  await act(async () =>
    pending.reject(new AgentFileError('Synthetic conflict', 409, 'file_conflict')),
  );
  await screen.findByText('The file changed; refresh before saving.');
  const reload = deferred<Awaited<ReturnType<AgentFilesClient['read']>>>();
  read.mockReturnValueOnce(reload.promise);
  await userEvent.click(screen.getByRole('button', { name: 'Reload file' }));
  await userEvent.click(screen.getByRole('button', { name: 'Confirm' }));
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  await act(async () => reload.resolve(content('server edit', 'c'.repeat(64))));
  expect(await editor()).toHaveValue('server edit');
  expect(save()).toBeDisabled();
  expect(write).toHaveBeenCalledTimes(1);
});
