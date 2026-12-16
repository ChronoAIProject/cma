import { act, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AgentFileError } from '../../api/agentFiles';
import { deferred } from '../../data/testing/deferred.test-support';
import { available, environment } from '../AgentSidePanel.availability.fixture';
import {
  checking,
  content,
  digest,
  editor,
  fixture,
  receipt,
  select,
} from './FileWorkspace.saveLifetime.test-support';

it('withdraws a pending save at a newer read-only policy after returning from Home', async () => {
  const initial = { ...environment, agent_id: 'agent-one', files: available, policy_revision: 1 };
  const loadEnvironment = vi.fn(async () => initial);
  const { pending, write, show } = await fixture(undefined, loadEnvironment);
  const signal = write.mock.calls[0]?.[2]?.signal;
  show('home');
  expect(signal?.aborted).toBe(false);
  loadEnvironment.mockResolvedValue({
    ...initial,
    policy_revision: 2,
    files: { ...available, writable: false },
  });
  show('files');
  await waitFor(() => expect(signal?.aborted).toBe(true));
  await act(async () => pending.resolve(receipt));
  const panel = await screen.findByRole('tabpanel', { name: 'Files' });
  expect(within(panel).queryByText('File saved.')).toBeNull();
  expect(screen.queryByText('File saved.')).toBeNull();
  expect(write).toHaveBeenCalledTimes(1);
});

it('retries a failed read before restoring a draft whose write was refused on Home', async () => {
  const { pending, read, show } = await fixture();
  show('home');
  await act(async () =>
    pending.reject(new AgentFileError('Write refused.', 403, 'resource_forbidden')),
  );
  read.mockRejectedValueOnce(new AgentFileError('File service unavailable.', 503));
  show('files');
  await select();
  const retry = await screen.findByRole('button', { name: 'Try again' });
  expect(screen.queryByRole('textbox', { name: 'Contents of notes.txt' })).toBeNull();
  const verified = deferred<ReturnType<typeof content>>();
  read.mockReturnValueOnce(verified.promise);
  await userEvent.click(retry);
  await waitFor(() => expect(read).toHaveBeenCalledTimes(3));
  expect(screen.queryByRole('textbox', { name: 'Contents of notes.txt' })).toBeNull();
  await act(async () => verified.resolve(content('original', digest)));
  const draft = await editor();
  expect(draft).toHaveValue('edited');
  expect(draft).toHaveAttribute('readonly');
});

it('keeps the admitted save through renewal and Home and verifies read access after withdrawal', async () => {
  const runtime = { state: 'live', runtimeVersion: 'runtime-one' } as const;
  const initial = {
    ...environment,
    agent_id: 'agent-one',
    runtime_incarnation: 'incarnation-one',
    files: available,
  };
  const loadEnvironment = vi.fn(async () => initial);
  const { pending, read, saveRecord, show, write } = await fixture(runtime, loadEnvironment);
  const admitted = saveRecord();
  expect(admitted).toMatchObject({
    kind: 'pending',
    input: { path: 'notes.txt', policyRevision: 1, originalDigest: digest, text: 'edited' },
  });
  const signal = write.mock.calls[0]?.[2]?.signal;

  show('files', 'owner', 0, false, checking);
  expect(screen.queryByRole('textbox', { name: 'Contents of notes.txt' })).toBeNull();
  expect(signal?.aborted).toBe(false);
  const checks = loadEnvironment.mock.calls.length;
  loadEnvironment.mockResolvedValue({ ...initial, policy_revision: 2 });
  show('files');
  await waitFor(() => expect(loadEnvironment.mock.calls.length).toBeGreaterThan(checks));
  expect(await editor()).toHaveValue('edited');
  expect(screen.getByRole('button', { name: 'Saving…' })).toBeDisabled();
  expect(saveRecord()).toBe(admitted);

  show('home');
  expect(screen.getByRole('main')).toHaveTextContent('Home');
  expect(signal?.aborted).toBe(false);
  expect(saveRecord()).toBe(admitted);
  const readsOnHome = read.mock.calls.length;
  loadEnvironment.mockResolvedValue({
    ...initial,
    policy_revision: 3,
    files: { ...available, writable: false },
  });
  await act(async () =>
    pending.reject(new AgentFileError('Write access withdrawn.', 403, 'resource_forbidden')),
  );
  expect(saveRecord()).toMatchObject({
    id: admitted?.id,
    kind: 'settled',
    input: { policyRevision: 1 },
    outcome: { kind: 'rejected', error: { status: 403 } },
  });
  expect(read).toHaveBeenCalledTimes(readsOnHome);

  read.mockRejectedValueOnce(new AgentFileError('File service unavailable.', 503));
  show('files');
  await select();
  const retry = await screen.findByRole('button', { name: 'Try again' });
  expect(read).toHaveBeenCalledTimes(readsOnHome + 1);
  expect(screen.queryByRole('textbox', { name: 'Contents of notes.txt' })).toBeNull();

  const verified = deferred<ReturnType<typeof content>>();
  read.mockReturnValueOnce(verified.promise);
  await userEvent.click(retry);
  await waitFor(() => expect(read).toHaveBeenCalledTimes(readsOnHome + 2));
  expect(screen.queryByRole('textbox', { name: 'Contents of notes.txt' })).toBeNull();
  await act(async () => verified.resolve(content('original', digest)));
  const draft = await editor();
  expect(draft).toHaveValue('edited');
  expect(draft).toHaveAttribute('readonly');
  expect(screen.queryByRole('button', { name: 'Try again' })).toBeNull();
  expect(screen.queryByText('File saved.')).toBeNull();
  expect(write).toHaveBeenCalledOnce();
});
