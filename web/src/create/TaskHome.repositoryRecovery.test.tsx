import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { ApiError } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import type { AgentLifecycleOperationView } from '../api/client';
import { TaskHome } from './TaskHome';
import {
  repositoryClient,
  repositoryFailure,
  retainedRepositoryTask,
} from './repositoryFailure.fixtures';

const waitToken = 'a'.repeat(64);
const target = { type: 'sandbox_profile', profile: { id: 'profile', revision: 1 } } as const;
const root = 'https://nyx.example/keys';

function waiting(typed: boolean): AgentLifecycleOperationView {
  return {
    id: repositoryFailure.id,
    status: 'waiting_for_connection',
    phase: 'repository_access',
    events: [],
    repository_wait_token: waitToken,
    connection: {
      target,
      services: ['api-github'],
      ...(typed && {
        repository_access: 'insufficient_scope' as const,
        repository_scope_repair: {
          connection_id: 'weak',
          operation: 'private_repository_read' as const,
          required_scope: 'repo' as const,
          manage_url: root + '/weak',
        },
      }),
    },
  };
}
function inventory() {
  let calls = 0;
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => {
      const connections = [
        { id: 'weak', label: 'Default', granted_scopes: ['read:user'], manage_url: root + '/weak' },
        {
          id: 'alternate',
          label: 'Alternate',
          granted_scopes: ['repo'],
          manage_url: root + '/alternate',
        },
      ];
      if (++calls % 2 === 0) connections.reverse();
      return Response.json({ owner: 'owner', github: { manage_url: root, connections } });
    }),
  );
}
function resumed() {
  return { id: repositoryFailure.id, phase: 'repository_access', status: 'queued', events: [] };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  sessionStorage.clear();
});

it.each([false, true])(
  'verifies the selected entry for the same task (typed refusal %s)',
  async (typed) => {
    inventory();
    const retained = retainedRepositoryTask('owner', false);
    let current = waiting(typed);
    const verify = vi.fn(async () => {
      current = resumed();
      return current;
    });
    const client = repositoryClient({
      readAgentLifecycle: async () => current,
      verifyAgentLifecycleRepository: verify,
    });
    render(<TaskHome client={client} viewerId="owner" canCreateSandbox onCreated={vi.fn()} />);
    if (!typed) {
      for (let count = 0; count < 2; count += 1) {
        fireEvent.click(await screen.findByRole('button', { name: 'Choose a GitHub connection' }));
        fireEvent.click(
          await screen.findByRole('button', { name: 'Select Alternate (alternate)' }),
        );
        fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
        await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
      }
      fireEvent.click(await screen.findByRole('button', { name: 'Choose a GitHub connection' }));
    }
    const select = await screen.findByRole('button', { name: 'Select Alternate (alternate)' });
    const confirm = screen.getByRole('button', { name: 'Verify and continue original task' });
    expect(confirm).toBeDisabled();
    expect(select).toHaveAttribute('aria-pressed', 'false');
    expect(verify).not.toHaveBeenCalled();
    fireEvent.click(select);
    fireEvent.click(confirm);
    await waitFor(() => expect(verify).toHaveBeenCalledOnce());
    expect(verify).toHaveBeenCalledWith(
      repositoryFailure.id,
      { connection_id: 'alternate', wait_token: waitToken },
      { signal: expect.any(AbortSignal) },
    );
    expect(client.createAgentLifecycle).not.toHaveBeenCalled();
    expect(sessionStorage.getItem(retained.key)).toBe(retained.raw);
  },
);

it('reads the original task after a lost verification response', async () => {
  inventory();
  const retained = retainedRepositoryTask('owner', false);
  const read = vi.fn(async (id: string) => ({ ...waiting(true), id }));
  const verify = vi.fn(async () => {
    read.mockResolvedValue(resumed());
    throw new TypeError('lost response');
  });
  const client = repositoryClient({
    readAgentLifecycle: read,
    verifyAgentLifecycleRepository: verify,
  });
  render(<TaskHome client={client} viewerId="owner" canCreateSandbox onCreated={vi.fn()} />);
  fireEvent.click(await screen.findByRole('button', { name: 'Select Alternate (alternate)' }));
  await act(async () =>
    fireEvent.click(screen.getByRole('button', { name: 'Verify and continue original task' })),
  );
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  expect(read.mock.calls.every(([id]) => id === repositoryFailure.id)).toBe(true);
  expect(client.createAgentLifecycle).not.toHaveBeenCalled();
  expect(verify).toHaveBeenCalledOnce();
  expect(sessionStorage.getItem(retained.key)).toBe(retained.raw);
});

it('keeps the task waiting when the selected connection fails verification', async () => {
  inventory();
  const retained = retainedRepositoryTask('owner', false);
  const read = vi.fn(async () => waiting(true));
  const verify = vi.fn(async () => {
    throw new ApiError(
      503,
      'Repository verification unavailable',
      'repository_verification_unavailable',
    );
  });
  const client = repositoryClient({
    readAgentLifecycle: read,
    verifyAgentLifecycleRepository: verify,
  });
  render(<TaskHome client={client} viewerId="owner" canCreateSandbox onCreated={vi.fn()} />);
  fireEvent.click(await screen.findByRole('button', { name: 'Select Alternate (alternate)' }));
  const confirm = screen.getByRole('button', { name: 'Verify and continue original task' });
  fireEvent.click(confirm);
  await screen.findByText(
    'This connection could not continue the task. Review the latest status before trying again.',
  );
  expect(confirm).toBeDisabled();
  expect(read).toHaveBeenCalledTimes(2);
  expect(client.createAgentLifecycle).not.toHaveBeenCalled();
  expect(sessionStorage.getItem(retained.key)).toBe(retained.raw);
});
