import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { App } from './App';
import './agent/AgentRoutes';
import { AuthContextProvider } from './auth/context';
import { tabCleanup } from './tabCleanup';
import { createMockAuthProvider } from './test/mock';
import { CmaClientProvider } from './api/context';
import { AGENT_DETAIL, agentClient } from './test/agent';
import { connectionClient } from './connections/client';
import { lifecycleStorageKey } from './create/lifecycleIntent';
import { creationClient } from './test/creation';
import { sandboxFixture, workspaceFixture } from './test/hierarchy';
import { taskExperience } from './test/taskExperience';
import { AVAILABLE_CAPACITY } from './test/capacity';
import {
  AGENT_PROFILE,
  SANDBOX_PROFILE,
  WORKSPACE_PROFILE,
  documentClient,
  marketplaceClient,
} from './test/profiles';

afterEach(() => {
  window.history.replaceState({}, '', '/');
  sessionStorage.clear();
  vi.restoreAllMocks();
});

function renderCreationApp(client: ReturnType<typeof agentClient>) {
  const provider = createMockAuthProvider({ initiallyAuthenticated: true });
  const creation = creationClient();
  const draw = (client: ReturnType<typeof agentClient>) => (
    <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
      <CmaClientProvider client={client} creation={creation}>
        <App />
      </CmaClientProvider>
    </AuthContextProvider>
  );
  const view = render(draw(client));
  const sidebar = () =>
    within(screen.getByRole('complementary', { name: 'Application navigation' }));
  return {
    newAgent: () => sidebar().getByRole('button', { name: 'New agent' }),
    search: () => sidebar().getByRole('button', { name: 'Search' }),
    replaceClient: (client: ReturnType<typeof agentClient>) => view.rerender(draw(client)),
  };
}

function nextPaint() {
  return act(async () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
}

it.each(['focus', 'interaction', 'navigation', 'replacement'] as const)(
  'honors the pending New agent focus request through %s',
  async (outcome) => {
    window.history.replaceState({}, '', '/agents/agt_1');
    let release!: () => void;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    const app = renderCreationApp(
      agentClient({
        readTaskCreationSupport: async () => {
          await held;
          return true;
        },
        readSandboxCapacity: async () => {
          await held;
          return AVAILABLE_CAPACITY;
        },
        taskExperience: taskExperience('mock-subject'),
      }),
    );
    await screen.findByRole('heading', { name: AGENT_DETAIL.title });
    fireEvent.click(app.newAgent());
    expect(await screen.findByText('Loading Home')).toBeVisible();
    await nextPaint();
    expect(screen.queryByRole('textbox', { name: 'Your task' })).not.toBeInTheDocument();

    if (outcome === 'interaction') {
      const search = app.search();
      fireEvent.pointerDown(search);
      search.focus();
    }
    if (outcome === 'navigation') {
      const navigate = (path: string) =>
        act(() => {
          window.history.replaceState({}, '', path);
          window.dispatchEvent(new PopStateEvent('popstate'));
        });
      navigate('/agents/agt_1');
      await screen.findByRole('heading', { name: AGENT_DETAIL.title });
      navigate('/agent-manager');
    }
    if (outcome === 'replacement') app.replaceClient(agentClient());
    await act(async () => release());
    const composer = await screen.findByRole('textbox', { name: 'Your task' });
    await nextPaint();
    if (outcome === 'focus') {
      expect(composer).toHaveFocus();
      await userEvent.setup().keyboard('Draft task');
      expect(composer).toHaveValue('Draft task');
    } else expect(composer).not.toHaveFocus();
  },
);

it.each(['ready', 'unavailable', 'focus moved'] as const)(
  'keeps a forward Tab inside Home after returning from account deletion (%s)',
  async (outcome) => {
    window.history.replaceState({}, '', '/account/deletion');
    let release!: () => void;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    const app = renderCreationApp(
      agentClient({
        readSandboxCapacity: async () => {
          await held;
          if (outcome === 'unavailable') throw new Error('Capacity unavailable');
          return AVAILABLE_CAPACITY;
        },
      }),
    );
    const user = userEvent.setup();
    const back = await screen.findByRole('button', { name: 'Back to CMA' });
    back.focus();
    await user.keyboard('{Enter}');
    const loading = await screen.findByText('Loading Home');
    const main = screen.getByRole('main');
    expect(main).toHaveFocus();

    await user.tab();
    expect(loading).toHaveFocus();

    if (outcome === 'focus moved') app.search().focus();
    await act(async () => release());
    await screen.findByRole('textbox', { name: 'Your task' });
    if (outcome === 'focus moved') {
      expect(app.search()).toHaveFocus();
    } else {
      expect(main.contains(document.activeElement)).toBe(true);
      expect(main).not.toHaveFocus();
    }
  },
);

it('focuses a mounted Home input on activation and leaves it alone on refresh', async () => {
  window.history.replaceState({}, '', '/agent-manager');
  const app = renderCreationApp(agentClient());
  const composer = await screen.findByRole('textbox', { name: 'Your task' });
  for (let activation = 0; activation < 2; activation++) {
    fireEvent.click(app.newAgent());
    await waitFor(() => expect(composer).toHaveFocus());
    app.search().focus();
    fireEvent.focus(window);
    await nextPaint();
    expect(app.search()).toHaveFocus();
    expect(screen.getByRole('textbox', { name: 'Your task' })).toBe(composer);
  }
});

it('keeps focus inside the manual dialog when the task composer is unavailable', async () => {
  window.history.replaceState({}, '', '/agent-manager');
  const app = renderCreationApp(
    agentClient({
      taskExperience: taskExperience('mock-subject', false),
      createAgentLifecycle: vi.fn(),
    }),
  );
  await waitFor(() => expect(app.newAgent()).not.toHaveAttribute('aria-disabled'));
  fireEvent.click(app.newAgent());
  const dialog = await screen.findByRole('dialog', { name: 'New agent' });
  await nextPaint();
  expect(dialog).toContainElement(document.activeElement as HTMLElement);
});

it('discards a GitHub-waiting task across history, reload, and New agent from another Agent', async () => {
  window.history.replaceState({}, '', '/agents/agt_1');
  const target = {
    type: 'sandbox_profile',
    profile: { id: 'profile-owned', revision: 1 },
  } as const;
  const check = vi.spyOn(connectionClient, 'check').mockImplementation(async (request) => ({
    owner: 'mock-subject',
    ready: request.type !== 'sandbox_profile',
    checked_at: '2026-11-24T00:00:00Z',
    services:
      request.type === 'sandbox_profile'
        ? [
            {
              service: 'api-github',
              display_name: 'GitHub',
              kind: 'nyxid',
              state: 'missing',
              connection_mode: 'hosted',
            },
          ]
        : [],
  }));
  const create = vi
    .fn<NonNullable<ReturnType<typeof agentClient>['createAgentLifecycle']>>()
    .mockImplementation(async (body) => ({
      id: body.repository ? 'repository-operation' : 'independent-operation',
      status: 'queued',
    }));
  const client = agentClient({
    createAgentLifecycle: create,
    taskExperience: taskExperience('mock-subject'),
    readTaskCreationSupport: async () => true,
    readTaskRepositorySupport: async () => true,
    readAgentLifecycle: async (id) =>
      id === 'repository-operation'
        ? {
            id,
            status: 'waiting_for_connection',
            phase: 'sandbox_ready',
            connection: { services: ['api-github'], target },
            events: [],
          }
        : { id, status: 'queued', phase: 'admission', events: [] },
  });
  const app = () => (
    <AuthContextProvider
      tabCleanup={tabCleanup}
      provider={createMockAuthProvider({ initiallyAuthenticated: true })}
    >
      <CmaClientProvider client={client} creation={creationClient()}>
        <App />
      </CmaClientProvider>
    </AuthContextProvider>
  );
  const newAgent = () =>
    within(screen.getByRole('complementary', { name: 'Application navigation' })).getByRole(
      'button',
      { name: 'New agent' },
    );
  const first = render(app());
  await screen.findByRole('heading', { name: AGENT_DETAIL.title });
  fireEvent.click(newAgent());
  const composer = await screen.findByLabelText<HTMLTextAreaElement>('Your task');
  const task = within(composer.form!);
  fireEvent.change(composer, { target: { value: 'Inspect the repository' } });
  fireEvent.click(task.getByRole('button', { name: 'Add git repo' }));
  fireEvent.change(screen.getByLabelText('GitHub repository'), {
    target: { value: 'https://github.com/example/project' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Add repo' }));
  const start = task.getByRole('button', { name: 'Start task' });
  await waitFor(() => expect(start).toBeEnabled());
  fireEvent.click(start);

  fireEvent.click(await screen.findByRole('button', { name: 'Continue original task' }));
  const wizard = await screen.findByRole('dialog', { name: 'Connect your accounts' });
  expect(check).toHaveBeenCalledWith(target, undefined, expect.any(AbortSignal));
  fireEvent.click(within(wizard).getByRole('button', { name: 'Close' }));

  const storageKey = lifecycleStorageKey('mock-subject');
  const original = sessionStorage.getItem(storageKey);
  expect(original).toContain('repository-operation');
  fireEvent.click(screen.getByRole('button', { name: 'Discard task' }));
  const confirmation = screen.getByText('Discard this saved task and start over in this tab?');
  expect(confirmation).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Keep it' }));
  expect(sessionStorage.getItem(storageKey)).toBe(original);
  expect(screen.getByRole('button', { name: 'Continue original task' })).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Discard task' }));
  fireEvent.click(screen.getByRole('button', { name: 'Discard task' }));

  const expectFreshForm = async () => {
    const fresh = await screen.findByLabelText<HTMLTextAreaElement>('Your task');
    expect(fresh).toHaveValue('');
    expect(screen.queryByRole('region', { name: 'Submitted task' })).not.toBeInTheDocument();
    expect(within(fresh.form!).getByRole('button', { name: 'Add git repo' })).toBeVisible();
    expect(sessionStorage.getItem(storageKey)).toBeNull();
  };
  await expectFreshForm();
  window.history.back();
  await screen.findByRole('heading', { name: AGENT_DETAIL.title });
  window.history.forward();
  await expectFreshForm();
  window.history.back();
  await screen.findByRole('heading', { name: AGENT_DETAIL.title });
  fireEvent.click(newAgent());
  await expectFreshForm();
  first.unmount();
  render(app());
  await expectFreshForm();

  fireEvent.change(screen.getByLabelText('Your task'), { target: { value: 'Write an outline' } });
  const next = screen.getByRole('button', { name: 'Start task' });
  await waitFor(() => expect(next).toBeEnabled());
  fireEvent.click(next);
  await waitFor(() => expect(create).toHaveBeenCalledTimes(2));
  expect(create.mock.calls[1]?.[0]).toEqual({
    name: 'New task',
    initial_message: 'Write an outline',
  });
  expect(create.mock.calls[1]?.[1].idempotencyKey).not.toBe(
    create.mock.calls[0]?.[1].idempotencyKey,
  );
});

it('retires the profile-driven Sandbox creation entry from the Agent Manager home', async () => {
  window.history.replaceState({}, '', '/agent-manager');
  render(
    <AuthContextProvider
      tabCleanup={tabCleanup}
      provider={createMockAuthProvider({ initiallyAuthenticated: true })}
    >
      <CmaClientProvider client={agentClient()} creation={creationClient()}>
        <App />
      </CmaClientProvider>
    </AuthContextProvider>,
  );
  await screen.findByRole('textbox', { name: 'Your task' });
  const newAgent = within(
    screen.getByRole('complementary', { name: 'Application navigation' }),
  ).getByRole('button', { name: 'New agent' });
  expect(newAgent).toHaveClass('sidebar__agent-button', 'sidebar__new--active');
  expect(newAgent).not.toHaveAttribute('aria-current');
  expect(screen.queryByRole('button', { name: 'New sandbox' })).not.toBeInTheDocument();
});

it('keeps Marketplace profile revisions read-only while creation moves to Agent Manager', async () => {
  window.history.replaceState({}, '', '/marketplace/sandbox/sbp_research');
  const readMarketplace = vi.fn(marketplaceClient().readMarketplace);
  const profiles = {
    agent: documentClient(AGENT_PROFILE),
    workspace: documentClient(WORKSPACE_PROFILE),
    sandbox: documentClient(SANDBOX_PROFILE),
    marketplace: marketplaceClient({ readMarketplace }),
  };
  render(
    <AuthContextProvider
      tabCleanup={tabCleanup}
      provider={createMockAuthProvider({ initiallyAuthenticated: true })}
    >
      <CmaClientProvider client={agentClient()} profiles={profiles} creation={creationClient()}>
        <App />
      </CmaClientProvider>
    </AuthContextProvider>,
  );
  await screen.findByRole('heading', { name: 'Configure Agents directly' });
  expect(screen.queryByRole('button', { name: 'Use' })).not.toBeInTheDocument();
  expect(screen.getByText(/Agent setup is now saved inline/)).toBeInTheDocument();
  expect(readMarketplace).not.toHaveBeenCalled();
});

it('does not offer Sandbox creation without its distinct capability', async () => {
  window.history.replaceState({}, '', '/agent-manager');
  render(
    <AuthContextProvider
      tabCleanup={tabCleanup}
      provider={createMockAuthProvider({
        initiallyAuthenticated: true,
        capabilities: ['use_own_sandboxes'],
      })}
    >
      <CmaClientProvider client={agentClient()} creation={creationClient()}>
        <App />
      </CmaClientProvider>
    </AuthContextProvider>,
  );
  await screen.findByRole('textbox', { name: 'Your task' });
  expect(screen.queryByRole('button', { name: 'New sandbox' })).not.toBeInTheDocument();
});
it('creates the Agent in the Workspace whose row opened New agent', async () => {
  window.history.replaceState({}, '', '/agent-manager');
  const createAgentLifecycle = vi.fn().mockRejectedValue(new Error('Lost create response'));
  const workspace = workspaceFixture();
  const otherWorkspace = {
    ...workspace,
    id: 'wsp_2',
    name: 'other',
    path: '/workspaces/other',
    source: { type: 'empty' } as const,
    resolvedCommit: undefined,
    worktreeCount: 0,
    agentCount: 0,
    worktrees: [],
    agents: [],
  };
  const sandbox = {
    ...sandboxFixture(),
    workspaceCount: 2,
    workspaces: [workspace, otherWorkspace],
  };
  render(
    <AuthContextProvider
      tabCleanup={tabCleanup}
      provider={createMockAuthProvider({ initiallyAuthenticated: true })}
    >
      <CmaClientProvider
        client={agentClient({
          createAgentLifecycle,
          listSandboxes: async () => ({ items: [sandbox] }),
          readSandbox: async () => sandbox,
          readWorkspace: async (id) => (id === otherWorkspace.id ? otherWorkspace : workspace),
          readTaskCreationSupport: async () => true,
          taskExperience: taskExperience('mock-subject'),
        })}
        creation={creationClient()}
      >
        <App />
      </CmaClientProvider>
    </AuthContextProvider>,
  );
  const actor = userEvent.setup();
  await actor.click(
    within(await screen.findByRole('complementary', { name: 'Application navigation' })).getByRole(
      'button',
      { name: 'Environments' },
    ),
  );
  await actor.click(await screen.findByRole('button', { name: 'Expand Atlas' }));
  await actor.click(
    await screen.findByRole('button', { name: 'Options for /workspaces/chrono-bot' }),
  );
  await actor.click(screen.getByRole('menuitem', { name: 'New agent' }));
  const dialog = await screen.findByRole('dialog', { name: 'New task' });
  expect(within(dialog).getByText('Creating in Workspace chrono-bot')).toBeInTheDocument();
  expect(
    within(dialog).getByRole('heading', { name: 'New task in Workspace chrono-bot' }),
  ).toBeInTheDocument();
  expect(within(dialog).getByRole('button', { name: 'Add git repo' })).toBeDisabled();
  expect(within(dialog).getByRole('button', { name: 'Add git repo' })).toHaveAccessibleDescription(
    /Repository context is inherited/,
  );
  expect(screen.getAllByRole('dialog')).toHaveLength(1);
  await actor.type(within(dialog).getByLabelText('Your task'), 'Read the selected workspace');
  await actor.click(within(dialog).getByRole('button', { name: 'Start task' }));
  await waitFor(() => expect(createAgentLifecycle).toHaveBeenCalledOnce());
  expect(createAgentLifecycle.mock.calls[0]?.[0]).toEqual({
    name: 'New task',
    initial_message: 'Read the selected workspace',
    workspace_id: 'wsp_1',
  });
});

import './test/connectedAccounts';
