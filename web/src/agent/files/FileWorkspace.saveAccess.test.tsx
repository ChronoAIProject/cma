import { act, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AgentFileError } from '../../api/agentFiles';
import { deferred } from '../../data/testing/deferred.test-support';
import { available, environment } from '../AgentSidePanel.availability.fixture';
import {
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
