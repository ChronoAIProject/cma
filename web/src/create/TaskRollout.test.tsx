import { AVAILABLE_CAPACITY } from '../test/capacity';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import { unavailableClient, type CmaWebClient } from '../api/client';
import { taskExperience } from '../test/taskExperience';
import { ConsoleLanding, useHomeAgentEntry } from '../ConsoleLanding';
import { HomeMasthead } from '../shell/HomeMasthead';
import type { User } from '../auth/types';
import { Suspense } from 'react';

afterEach(() => {
  sessionStorage.clear();
  vi.restoreAllMocks();
});

it('offers ordinary manual Agent creation when task policy is disabled', async () => {
  const create = vi.fn().mockRejectedValue(new TypeError('uncertain receipt'));
  const sdk = createClient({
    fetch: async () =>
      Response.json({
        object: 'cma.ui.task_experience',
        schema_version: 1,
        account_id: 'owner',
        capabilities: {
          task_home_admission: false,
          suggested_followup_admission: false,
          desktop_enable: false,
          browser_takeover: false,
          replay_presentation: false,
        },
      }),
  });
  const client = {
    ...unavailableClient,
    readSandboxCapacity: async () => AVAILABLE_CAPACITY,
    taskExperience: sdk.taskExperience,
    readTaskCreationSupport: async () => true,
    createAgentLifecycle: create,
  };
  const user: User = {
    id: 'owner',
    handle: 'owner',
    visitor: false,
    capabilities: ['use_own_sandboxes', 'create_sandbox'],
  };
  function Landing() {
    const entry = useHomeAgentEntry({
      client,
      user,
      authEpoch: 0,
      navigationScope: '',
      scopeAccess: { kind: 'granted' },
      accessUncertain: false,
      onCreate: () => {},
    });
    return (
      <>
        <HomeMasthead action={entry.newAgent} />
        <ConsoleLanding
          client={client}
          user={user}
          route={{ kind: 'home' }}
          canCreate={entry.canCreate}
          checks={entry.checks}
          supportReader={entry.supportReader}
          onCloseManual={entry.onCloseManual}
          onCreated={() => {}}
        />
      </>
    );
  }
  await import('./TaskHome');
  await act(async () => {
    render(
      <Suspense fallback={null}>
        <Landing />
      </Suspense>,
    );
  });
  fireEvent.change(await screen.findByLabelText('Your task'), {
    target: { value: 'Policy-gated task' },
  });
  expect(screen.getByRole('button', { name: 'Start task' })).toBeDisabled();
  fireEvent.click(screen.getByRole('button', { name: 'New agent' }));
  expect(create).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Create agent' }));
  await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
  expect(create.mock.calls[0]?.[0]).not.toHaveProperty('initial_message');
  expect(create.mock.calls[0]?.[0]).not.toHaveProperty('desktop');
});

const authorizedUser: User = {
  id: 'owner',
  handle: 'owner',
  visitor: false,
  capabilities: ['use_own_sandboxes', 'create_sandbox'],
};

function pendingService() {
  let resolve!: (supported: boolean) => void;
  const pending = new Promise<boolean>((settle) => {
    resolve = settle;
  });
  const readTaskCreationSupport = vi.fn(() => pending);
  const policy = taskExperience(authorizedUser.id);
  const readPolicy = vi.fn(policy.read);
  const client: CmaWebClient = {
    ...unavailableClient,
    taskExperience: { ...policy, read: readPolicy },
    readTaskCreationSupport,
  };
  return { client, resolve, readTaskCreationSupport, readPolicy };
}

function CreationEntry({
  client,
  onCreate,
}: {
  readonly client: CmaWebClient;
  readonly onCreate: () => void;
}) {
  const entry = useHomeAgentEntry({
    client,
    user: authorizedUser,
    authEpoch: 0,
    navigationScope: '',
    scopeAccess: { kind: 'granted' },
    accessUncertain: false,
    onCreate,
  });
  return (
    <>
      {entry.supportReader}
      <HomeMasthead action={entry.newAgent} />
    </>
  );
}

it.each([false, true])(
  'keeps the replacement client pending before it settles as supported=%s',
  async (supported) => {
    const previous = pendingService();
    const current = pendingService();
    const onCreate = vi.fn();
    const view = render(<CreationEntry client={previous.client} onCreate={onCreate} />);
    const button = screen.getByRole('button', { name: 'New agent' });
    await waitFor(() => expect(previous.readTaskCreationSupport).toHaveBeenCalled());
    await act(async () => previous.resolve(true));
    expect(button).not.toHaveAttribute('aria-disabled');

    view.rerender(<CreationEntry client={current.client} onCreate={onCreate} />);
    await waitFor(() => expect(current.readTaskCreationSupport).toHaveBeenCalled());
    await waitFor(() => expect(current.readPolicy).toHaveBeenCalled());
    await act(async () => {});
    expect(screen.getByRole('button', { name: 'New agent' })).toBe(button);
    expect(button).toHaveAttribute('aria-busy', 'true');
    fireEvent.click(button);
    expect(onCreate).not.toHaveBeenCalled();

    await act(async () => current.resolve(supported));
    expect(button).not.toHaveAttribute('aria-busy');
    fireEvent.click(button);
    expect(onCreate).toHaveBeenCalledTimes(supported ? 1 : 0);
  },
);

it('ignores a late supported response from the previous creation client', async () => {
  const previous = pendingService();
  const current = pendingService();
  const onCreate = vi.fn();
  const view = render(<CreationEntry client={previous.client} onCreate={onCreate} />);
  await waitFor(() => expect(previous.readTaskCreationSupport).toHaveBeenCalled());
  view.rerender(<CreationEntry client={current.client} onCreate={onCreate} />);
  await waitFor(() => expect(current.readTaskCreationSupport).toHaveBeenCalled());
  await act(async () => previous.resolve(true));
  const button = screen.getByRole('button', { name: 'New agent' });
  expect(button).toHaveAttribute('aria-busy', 'true');
  fireEvent.click(button);
  expect(onCreate).not.toHaveBeenCalled();

  await act(async () => current.resolve(false));
  expect(button).toHaveAccessibleDescription('You can’t create agents here.');
  fireEvent.click(button);
  expect(onCreate).not.toHaveBeenCalled();
});
