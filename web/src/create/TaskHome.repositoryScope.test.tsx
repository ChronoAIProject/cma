import { render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { AgentLifecycleOperationView } from '../api/client';
import { TaskHome } from './TaskHome';
import { repositoryClient, retainedRepositoryTask } from './repositoryFailure.fixtures';

afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

it('names public_repo and links the selected GitHub connection when reopening a task with insufficient scope', async () => {
  const retained = retainedRepositoryTask('owner', false);
  const waiting: AgentLifecycleOperationView = {
    id: retained.intent.receipt.id,
    status: 'waiting_for_connection',
    phase: 'connect',
    events: [],
    connection: {
      services: ['api-github'],
      target: { type: 'sandbox_profile', profile: { id: 'profile', revision: 1 } },
      repository_access: 'insufficient_scope',
      repository_scope_repair: {
        connection_id: 'github-weak',
        operation: 'public_repository_write',
        required_scope: 'public_repo',
        manage_url: 'https://nyx.example/keys/github-weak',
      },
    },
  };
  const client = repositoryClient({ readAgentLifecycle: vi.fn(async () => waiting) });

  render(<TaskHome client={client} viewerId="owner" canCreateSandbox onCreated={vi.fn()} />);

  expect(await screen.findByText('public_repo')).toBeVisible();
  expect(
    screen.getByText('The selected GitHub connection needs additional permissions.'),
  ).toBeVisible();
  expect(screen.getByText('Your original task, repository and ref are saved.')).toBeVisible();
  const repair = screen.getByRole('link', {
    name: 'Manage permissions in NyxID (opens in a new tab)',
  });
  expect(repair).toHaveAttribute('href', 'https://nyx.example/keys/github-weak');
  expect(repair).toHaveAttribute('target', '_blank');
  expect(repair).toHaveAttribute('rel', 'noopener noreferrer');
  await waitFor(() =>
    expect(
      screen.getByRole('button', { name: 'Recheck and continue original task' }),
    ).toBeEnabled(),
  );
  expect(client.createAgentLifecycle).not.toHaveBeenCalled();
  expect(sessionStorage.getItem(retained.key)).toBe(retained.raw);
});
