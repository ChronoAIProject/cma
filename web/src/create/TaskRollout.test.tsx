import { AVAILABLE_CAPACITY } from '../test/capacity';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import { unavailableClient } from '../api/client';
import { ConsoleLanding, useHomeAgentEntry } from '../ConsoleLanding';
import { HomeMasthead } from '../shell/HomeMasthead';
import type { User } from '../auth/types';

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
      scopeReady: true,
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
          onCloseManual={entry.onCloseManual}
          onCreated={() => {}}
        />
      </>
    );
  }
  render(<Landing />);
  await act(async () => {});
  fireEvent.change(screen.getByLabelText('Your task'), { target: { value: 'Policy-gated task' } });
  expect(screen.getByRole('button', { name: 'Start task' })).toBeDisabled();
  fireEvent.click(screen.getByRole('button', { name: 'New agent' }));
  expect(create).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Create agent' }));
  await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
  expect(create.mock.calls[0]?.[0]).not.toHaveProperty('initial_message');
  expect(create.mock.calls[0]?.[0]).not.toHaveProperty('desktop');
});
