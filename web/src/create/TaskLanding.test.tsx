import { AVAILABLE_CAPACITY } from '../test/capacity';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { unavailableClient, type CmaWebClient } from '../api/client';
import { taskExperience } from '../test/taskExperience';
import { TaskHome } from './TaskHome';
import { taskDraftStorageKey } from './taskDraft';

afterEach(() => {
  sessionStorage.clear();
  vi.restoreAllMocks();
});

function draw(
  overrides: Partial<CmaWebClient> = {},
  scope: { workspaceId?: string; canCreateSandbox?: boolean } = {},
) {
  const create = vi.fn().mockRejectedValue(new Error('Receipt uncertain'));
  const client = {
    ...unavailableClient,
    readSandboxCapacity: async () => AVAILABLE_CAPACITY,
    taskExperience: taskExperience('owner'),
    readTaskCreationSupport: async () => true,
    readTaskRepositorySupport: async () => true,
    createAgentLifecycle: create,
    ...overrides,
  };
  const view = render(
    <TaskHome client={client} viewerId="owner" canCreateSandbox {...scope} onCreated={() => {}} />,
  );
  return { ...view, create };
}
function startTaskButton() {
  return screen.getByRole('button', { name: 'Start task' });
}

async function enabledButton(name: string) {
  return waitFor(() => {
    const button = screen.getByRole('button', { name });
    expect(button).toBeEnabled();
    return button;
  });
}

it('validates, normalizes, edits and removes a repository while preserving the task draft', async () => {
  const actor = userEvent.setup();
  const { container, create } = draw();
  await actor.type(screen.getByLabelText('Your task'), 'Preserve this task');
  const trigger = await enabledButton('Add git repo');
  await actor.click(trigger);
  const dialog = screen.getByRole('dialog', { name: 'Add git repo' });
  const repo = within(dialog).getByLabelText('GitHub repository');
  expect(screen.queryByRole('textbox', { name: 'Your task' })).not.toBeInTheDocument();
  expect(repo).toHaveFocus();
  const add = within(dialog).getByRole('button', { name: 'Add repo' });
  expect(add).toBeDisabled();
  await actor.type(repo, 'https://www.github.com/owner/repo');
  expect(add).toBeDisabled();
  await actor.clear(repo);
  await actor.type(repo, 'github.com/owner/repo.git/');
  expect(add).toBeEnabled();
  await actor.type(within(dialog).getByLabelText('Repository ref'), 'bad..ref');
  expect(add).toBeDisabled();
  expect(within(dialog).getByRole('alert')).toHaveTextContent('Enter a valid repository ref.');
  await actor.clear(within(dialog).getByLabelText('Repository ref'));
  await actor.type(within(dialog).getByLabelText('Repository ref'), 'feature/demo{Enter}');
  await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  expect(create).not.toHaveBeenCalled();
  expect(within(container).getByText('feature/demo', { exact: true })).toBeVisible();
  const key = taskDraftStorageKey('owner');
  expect(JSON.parse(sessionStorage.getItem(key)!)).toMatchObject({
    repositoryUrl: 'https://github.com/owner/repo',
    repositoryRef: 'feature/demo',
  });
  await actor.click(screen.getByRole('button', { name: 'owner/repo' }));
  expect(screen.getByLabelText('GitHub repository')).toHaveValue('https://github.com/owner/repo');
  expect(screen.getByLabelText('Repository ref')).toHaveValue('feature/demo');
  await actor.keyboard('{Escape}');
  await waitFor(() => expect(screen.getByRole('button', { name: 'owner/repo' })).toHaveFocus());
  await actor.click(screen.getByRole('button', { name: 'Remove repository' }));
  expect(screen.getByLabelText('Your task')).toHaveValue('Preserve this task');
  expect(screen.getByRole('button', { name: 'Add git repo' })).toBeEnabled();
});

it.each([false, true])(
  'keeps unsupported/contextual retained repositories removable: contextual=%s',
  async (contextual) => {
    const workspaceId = contextual ? 'workspace-owned' : undefined;
    sessionStorage.setItem(
      `cma:task-draft:${JSON.stringify([location.origin, 'owner', workspaceId ?? null, null])}`,
      JSON.stringify({
        version: 1,
        text: 'Retained task',
        repositoryUrl: 'https://github.com/owner/repo',
        repositoryRef: '',
      }),
    );
    let resolveRepositorySupport!: (supported: boolean) => void;
    const { create } = draw(
      {
        readTaskRepositorySupport: () =>
          new Promise<boolean>((resolve) => {
            resolveRepositorySupport = resolve;
          }),
      },
      { workspaceId },
    );
    const start = await enabledButton('Start task');
    await act(async () => resolveRepositorySupport(false));
    expect(screen.getByText('owner/repo')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'owner/repo' })).not.toBeInTheDocument();
    const remove = screen.getByRole('button', { name: 'Remove repository' });
    expect(remove).toHaveAccessibleDescription(contextual ? /inherited/ : /unavailable/);
    expect(screen.getByText('default')).toBeVisible();
    fireEvent.click(start);
    expect(await screen.findByRole('alert')).toHaveTextContent('Repository tasks are unavailable');
    expect(create).not.toHaveBeenCalled();
    fireEvent.click(remove);
    const add = screen.queryByRole('button', { name: 'Add git repo' });
    if (contextual) expect(add).toBeDisabled();
    else expect(add).not.toBeInTheDocument();
    expect(screen.getByLabelText('Your task')).toHaveValue('Retained task');
    await waitFor(() => expect(screen.getByLabelText('Your task')).toHaveFocus());
  },
);

it.each(['metaKey', 'ctrlKey'])(
  'submits once with %s+Enter, ignoring composing and empty input',
  async (modifier) => {
    let reject!: (error: Error) => void;
    const create = vi.fn(
      () =>
        new Promise<never>((_, fail) => {
          reject = fail;
        }),
    );
    draw({ createAgentLifecycle: create });
    const input = screen.getByLabelText('Your task');
    expect(startTaskButton()).toBeDisabled();
    fireEvent.change(input, { target: { value: ' \n ' } });
    fireEvent.keyDown(input, { key: 'Enter', [modifier]: true });
    expect(create).not.toHaveBeenCalled();
    fireEvent.change(input, { target: { value: 'Run once' } });
    await enabledButton('Start task');
    fireEvent.keyDown(input, { key: 'Enter', [modifier]: true, isComposing: true });
    expect(create).not.toHaveBeenCalled();
    fireEvent.keyDown(input, { key: 'Enter', [modifier]: true });
    fireEvent.keyDown(input, { key: 'Enter', [modifier]: true });
    fireEvent.click(startTaskButton());
    await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
    expect(screen.getByRole('status')).toHaveTextContent('Checking the original request');
    expect(screen.queryByRole('button', { name: 'Start task' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Send' })).toBeDisabled();
    await act(async () => reject(new Error('Receipt uncertain')));
    expect(screen.getByRole('status')).toHaveTextContent('Checking the original request');
    expect(screen.getByRole('button', { name: 'Recover original task' })).toBeEnabled();
  },
);

it.each(['queued', 'running', 'failed', 'waiting_for_connection', 'succeeded'])(
  'announces the appropriate accepted %s state',
  async (status) => {
    draw({
      createAgentLifecycle: async () => ({ id: 'operation', status: 'queued' }),
      readAgentLifecycle: async () => ({ id: 'operation', status, phase: 'queued', events: [] }),
    });
    fireEvent.change(screen.getByLabelText('Your task'), { target: { value: 'Prepare task' } });
    fireEvent.click(await enabledButton('Start task'));
    const expected =
      status === 'failed'
        ? 'Setup needs attention'
        : status === 'waiting_for_connection'
          ? 'Waiting for connection'
          : status === 'succeeded'
            ? 'Preparing your Agent'
            : 'Getting its cloud computer ready';
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(expected));
    expect(screen.getAllByRole('status')).toHaveLength(1);
    expect(screen.getByRole('button', { name: 'Send' })).toBeDisabled();
    const details = screen.getByText('Setup details').closest('details')!;
    expect(details).not.toHaveAttribute('open');
    expect(screen.queryByRole('region', { name: 'Agent provisioning progress' })).toBeNull();
    details.open = true;
    fireEvent(details, new Event('toggle'));
    expect(screen.getByText('Request accepted')).toBeVisible();
    expect(
      await screen.findByRole('region', { name: 'Agent provisioning progress' }),
    ).toBeVisible();
  },
);

it('uses the shared keyboard menu, exposes the sole radio, and returns focus on dismissal', async () => {
  const actor = userEvent.setup();
  draw();
  const trigger = screen.getByRole('button', { name: /^Cloud computer/ });
  await actor.click(trigger);
  expect(screen.getByRole('menuitemradio', { name: 'Cloud computer' })).toBeChecked();
  expect(screen.getAllByRole('menuitemradio')).toHaveLength(1);
  expect(screen.getByRole('menuitemradio')).toHaveFocus();
  await actor.keyboard('{ArrowDown}');
  expect(screen.getByRole('menuitemcheckbox', { name: 'Shared desktop' })).toHaveFocus();
  expect(screen.queryByRole('menuitemcheckbox', { name: 'Agent browser' })).not.toBeInTheDocument();
  await actor.keyboard('{Enter}');
  expect(screen.getByRole('menuitemcheckbox', { name: 'Shared desktop' })).toBeChecked();
  expect(trigger).toHaveTextContent('Shared desktop');
  await actor.keyboard('{Escape}');
  await waitFor(() => expect(trigger).toHaveFocus());
  expect(trigger).toHaveAttribute('aria-expanded', 'false');
  await actor.click(trigger);
  await actor.click(document.body);
  await waitFor(() => expect(trigger).toHaveAttribute('aria-expanded', 'false'));
});

it.each(['unsupported', 'permission'])(
  'keeps nonempty task admission disabled for %s',
  async (gate) => {
    let resolveSupport!: (supported: boolean) => void;
    const { create } = draw(
      {
        readTaskCreationSupport: () =>
          new Promise<boolean>((resolve) => {
            resolveSupport = resolve;
          }),
      },
      { canCreateSandbox: gate !== 'permission' },
    );
    const input = screen.getByLabelText('Your task');
    fireEvent.change(input, { target: { value: 'Task with content' } });
    await act(async () => resolveSupport(gate !== 'unsupported'));
    expect(startTaskButton()).toBeDisabled();
    fireEvent.keyDown(input, { key: 'Enter', ctrlKey: true });
    expect(create).not.toHaveBeenCalled();
  },
);

it.each([true, false])(
  'announces repository checking until support resolves to %s',
  async (supported) => {
    let resolve!: (value: boolean) => void;
    const { create } = draw({
      readTaskRepositorySupport: () =>
        new Promise<boolean>((done) => {
          resolve = done;
        }),
    });
    const add = screen.getByRole('button', { name: 'Add git repo' });
    expect(add).toBeDisabled();
    expect(add).toHaveAccessibleDescription('Checking repository support…');
    expect(
      screen.queryByText('Repository tasks are unavailable on this service.'),
    ).not.toBeInTheDocument();
    await act(async () => resolve(supported));
    if (supported) expect(add).toBeEnabled();
    else {
      expect(add).not.toBeInTheDocument();
      expect(
        screen.queryByText('Repository tasks are unavailable on this service.'),
      ).not.toBeInTheDocument();
    }
    expect(create).not.toHaveBeenCalled();
  },
);

it('does not call a pending repository check unsupported when submitting a retained draft', async () => {
  sessionStorage.setItem(
    `cma:task-draft:${JSON.stringify([location.origin, 'owner', null, null])}`,
    JSON.stringify({
      version: 1,
      text: 'Retained repository task',
      repositoryUrl: 'https://github.com/owner/repo',
    }),
  );
  let resolve!: (value: boolean) => void;
  let resolveCapacity!: (value: typeof AVAILABLE_CAPACITY) => void;
  const capacity = new Promise<typeof AVAILABLE_CAPACITY>((done) => {
    resolveCapacity = done;
  });
  const readSandboxCapacity = vi.fn(() => capacity);
  const { create } = draw({
    readSandboxCapacity,
    readTaskRepositorySupport: () =>
      new Promise<boolean>((done) => {
        resolve = done;
      }),
  });
  await waitFor(() => expect(readSandboxCapacity).toHaveBeenCalled());
  expect(startTaskButton()).toBeDisabled();
  await act(async () => resolveCapacity(AVAILABLE_CAPACITY));
  fireEvent.click(await enabledButton('Start task'));
  expect(screen.getByRole('alert')).toHaveTextContent(
    'Checking repository support. Wait for the check to finish before starting.',
  );
  expect(create).not.toHaveBeenCalled();
  await act(async () => resolve(false));
  fireEvent.click(await enabledButton('Start task'));
  expect(screen.getByRole('alert')).toHaveTextContent('Repository tasks are unavailable');
  expect(create).not.toHaveBeenCalled();
});

it('treats an absent repository support reader as unsupported immediately', () => {
  draw({ readTaskRepositorySupport: undefined });
  expect(screen.queryByRole('button', { name: 'Add git repo' })).not.toBeInTheDocument();
  expect(screen.queryByText('Checking repository support…')).not.toBeInTheDocument();
});

it('explains invalid and empty repository input on blur or Enter without native validation', async () => {
  const actor = userEvent.setup();
  draw();
  await actor.click(await enabledButton('Add git repo'));
  const repo = screen.getByLabelText('GitHub repository');
  expect(repo).toHaveAttribute('aria-required', 'true');
  expect(repo).not.toHaveAttribute('required');
  expect(repo.closest('form')).toHaveAttribute('novalidate');
  await actor.type(repo, 'not-a-repository');
  expect(repo).toHaveAttribute('aria-invalid', 'false');
  await actor.tab();
  expect(repo).toHaveAttribute('aria-invalid', 'true');
  expect(repo).toHaveAccessibleDescription(
    'Enter owner/repository or a github.com repository URL.',
  );
  await actor.clear(repo);
  await actor.type(repo, '{Enter}');
  expect(screen.getByRole('alert')).toHaveTextContent(
    'Enter owner/repository or a github.com repository URL.',
  );
  await actor.type(repo, 'owner/repo');
  expect(repo).toHaveAttribute('aria-invalid', 'false');
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Add repo' })).toBeEnabled();
});

it('keeps contextual task entry compact and describes the existing Sandbox truthfully', async () => {
  draw(
    { createAgentLifecycle: async () => ({ id: 'contextual-operation', status: 'queued' }) },
    { workspaceId: 'workspace-owned' },
  );
  expect(
    screen.queryByRole('heading', { name: 'What should your Agent work on?' }),
  ).not.toBeInTheDocument();
  expect(screen.queryByText('New agent', { exact: true })).not.toBeInTheDocument();
  expect(screen.getByText('In this Workspace')).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: /^Cloud computer/ }));
  expect(screen.getByRole('menuitemradio', { name: 'Cloud computer' })).toHaveAccessibleDescription(
    "This Sandbox's existing Linux machine",
  );
  fireEvent.keyDown(document, { key: 'Escape' });
  fireEvent.change(screen.getByLabelText('Your task'), { target: { value: 'Use this workspace' } });
  fireEvent.click(await enabledButton('Start task'));
  await waitFor(() =>
    expect(screen.getByRole('status')).toHaveTextContent('Getting its cloud computer ready'),
  );
  expect(screen.getByRole('region', { name: 'Original request' })).toHaveTextContent(
    'Use this workspace',
  );
  const details = screen.getByText('Setup details').closest('details')!;
  details.open = true;
  fireEvent(details, new Event('toggle'));
  expect(screen.getByText('Request accepted')).toBeVisible();
  expect(details.querySelector('time')).toBeNull();
});

it.each([
  ['Macintosh', 'Meta+Enter'],
  ['Linux', 'Control+Enter'],
])('exposes the task shortcut on %s', (userAgent, shortcut) => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(userAgent);
  draw();
  expect(screen.getByLabelText('Your task')).toHaveAttribute('aria-keyshortcuts', shortcut);
});
