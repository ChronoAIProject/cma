import { createRef } from 'react';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { ManagerNavigation, type EnvironmentNavigationHandle } from './ManagerNavigation';
import { PersonalSandboxHandoff } from './personalSandboxHandoff';
import type { TreePermissions, TreeProps } from './Tree';
import type { AgentStatus } from '../api/types';
import { navigationFixture, sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { chooseOption, expandNavigationFilters } from '../test/select';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { ApiError, createClient } from '@cma/client';
import { CmaClientProvider } from '../api/context';
import { unavailableClient } from '../api/client';
import { deferred } from '../data/testing/deferred.test-support';
import { useNavigation } from './navigation';

const permissions: TreePermissions = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: false,
  deleteSandbox: false,
  removeWorkspace: false,
  stopAgent: false,
  deleteAgent: false,
  exportHistory: false,
};
const refreshActions = { refresh: vi.fn(), refreshFromEvent: vi.fn() };
const props = {
  scope: '',
  route: { kind: 'agent_manager' } as const,
  viewerId: 'navigation-viewer',
  permissions,
  pending: false,
  busySandboxIds: new Set<string>(),
  deletingSandboxIds: new Set<string>(),
  onScope: vi.fn(),
  onViewDeletion: vi.fn(),
  onNavigate: vi.fn(),
  onAction: vi.fn(),
};

it('starts with all personal Agents, retains each status filter and the Sandbox tree disclosure', async () => {
  render(
    <ManagerNavigation
      {...props}
      navigation={{ status: 'ready', items: navigationFixture(), ...refreshActions }}
    />,
  );
  const user = userEvent.setup();
  expect(screen.getByText('Tasks')).toBeVisible();
  const summary = { selector: '.navigation-filters__summary' };
  const filter = screen.getByRole('button', { name: 'Filter' });
  // Defaults are not restated: no dot, no summary line, no description.
  expect(document.querySelector('.navigation-filters__summary')).toBeNull();
  expect(filter.querySelector('.navigation-filters__dot')).toBeNull();
  expect(filter).not.toHaveAttribute('aria-describedby');
  await user.click(filter);
  expect(screen.getByRole('button', { name: 'Agent status filter' })).toHaveTextContent(
    'All statuses',
  );
  expect(screen.getByRole('tree', { name: 'Personal Agents' })).toHaveTextContent('Agent one');
  await chooseOption(user, 'Agent status filter', 'Working');
  expect(screen.queryByRole('link', { name: /Agent one/ })).not.toBeInTheDocument();
  expect(filter).toHaveAccessibleDescription('Working');
  expect(filter.querySelector('.navigation-filters__dot')).not.toBeNull();
  expect(screen.getByText('Working', summary)).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Environments' }));
  expect(filter).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('group', { name: 'Navigation filters' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Environments' })).toHaveFocus();
  await expandNavigationFilters(user);
  expect(screen.getByRole('button', { name: 'Sandbox status filter' })).toHaveTextContent(
    'All statuses',
  );
  // Each view has its own status, so the Sandbox view is back at its defaults.
  expect(document.querySelector('.navigation-filters__summary')).toBeNull();
  expect(filter.querySelector('.navigation-filters__dot')).toBeNull();
  expect(screen.getByRole('tree', { name: 'Active sandboxes' })).not.toHaveTextContent(
    'chrono-bot',
  );
  await user.click(screen.getByRole('button', { name: 'Expand Atlas' }));
  expect(screen.getByRole('tree', { name: 'Active sandboxes' })).toHaveTextContent('chrono-bot');
  await user.click(screen.getByRole('button', { name: 'Collapse Atlas' }));
  await user.click(screen.getByRole('button', { name: 'Tasks' }));
  expect(screen.getByRole('button', { name: 'Agent status filter' })).toHaveTextContent('Working');
  await user.click(screen.getByRole('button', { name: 'Environments' }));
  expect(screen.getByRole('button', { name: 'Expand Atlas' })).toBeInTheDocument();
  expect(screen.queryByRole('link', { name: /Agent one/ })).not.toBeInTheDocument();
});

it('shows visible task states alongside static posters and respects parent lifecycle barriers', async () => {
  const draw = (sandbox: 'active' | 'paused', agent: AgentStatus) => (
    <ManagerNavigation
      {...props}
      navigation={{ status: 'ready', items: navigationFixture(sandbox, agent), ...refreshActions }}
    />
  );
  const view = render(draw('active', 'ready'));
  const cases = [
    ['active', 'ready', 'rest', 'Status unavailable'],
    ['active', 'starting', 'preparing', 'Preparing'],
    ['active', 'working', 'working', 'Working'],
    ['active', 'waiting_approval', 'question', 'Waiting for approval'],
    ['active', 'failed', 'failed', 'Failed'],
    ['active', 'stopped', 'rest', 'Stopped'],
    ['paused', 'working', 'rest', 'Paused'],
  ] as const;
  for (const [sandbox, agent, action, taskWord] of cases) {
    view.rerender(draw(sandbox, agent));
    const name = new RegExp(`^Agent one,\\s*${taskWord}`);
    const row = screen.getByRole('treeitem', { name });
    expect(screen.getByRole('link', { name })).toBe(row.querySelector('a'));
    expect(within(row).getByText(taskWord)).toBeVisible();
    expect(row.querySelector('img')?.getAttribute('src')).toContain(`/${action}/poster-`);
    expect(row.querySelector('.agent-mascot__sprite')).toBeNull();
    expect(row.querySelector('.agent-mascot__artwork')).toHaveAttribute('aria-hidden', 'true');
    expect(row.getAttribute('aria-label')).not.toMatch(/\d{4}-\d\d-\d\dT/);
    expect(row.querySelector('.task-running__dot') !== null).toBe(taskWord === 'Working');
    if (taskWord === 'Preparing')
      expect(row.querySelector('.task-ready')).toHaveTextContent('Preparing');
    else if (taskWord !== 'Working') expect(row.querySelector('time')).toHaveAttribute('dateTime');
  }
  const user = userEvent.setup();
  await expandNavigationFilters(user);
  await chooseOption(user, 'Agent status filter', 'Paused');
  expect(screen.getByRole('link', { name: /Agent one/ })).toHaveTextContent('Paused');
  await chooseOption(user, 'Agent status filter', 'Working');
  expect(screen.queryByRole('link', { name: /Agent one/ })).not.toBeInTheDocument();
  view.rerender(
    <ManagerNavigation
      {...props}
      navigation={{ status: 'ready', items: navigationFixture(), ...refreshActions }}
    />,
  );
  await user.click(screen.getByRole('button', { name: 'Environments' }));
  const live = screen.getByRole('tree', { name: 'Active sandboxes' });
  expect(live.querySelector('.tree-row__state .statedot')).toHaveAttribute('data-state', 'neutral');
  expect(live.querySelectorAll('.statedot[data-state="done"]')).toHaveLength(0);
});

it.each([undefined, 401, 403, 404])(
  'updates the live Agent summary while preserving a sibling refusal (%s)',
  async (status) => {
    const healthy = sandboxFixture();
    const sibling = {
      ...healthy,
      id: 'sbx_sibling',
      workspaces: [],
      workspaceCount: 0,
      worktreeCount: 0,
      agentCount: 0,
    };
    const current = workspaceFixture();
    const working = { ...current.agents[0]!, taskStatus: 'working' as const };
    const updatedAt = '2026-11-06T00:00:00Z';
    const completion = deferred<typeof current>();
    const readWorkspace = vi
      .fn()
      .mockResolvedValueOnce({ ...current, agents: [working] })
      .mockImplementation(() => completion.promise);
    let refusal = status;
    const readSandbox = vi.fn(async (id: string) => {
      if (id === healthy.id) return healthy;
      if (refusal !== undefined) throw new ApiError(refusal, 'Synthetic refusal');
      return sibling;
    });
    const listSandboxes = vi.fn(async () => ({ items: [healthy, sibling] }));
    const client = agentClient({ listSandboxes, readSandbox, readWorkspace });

    function Reader({ changed = false }: { changed?: boolean }) {
      const navigation = useNavigation(client, 0, true, undefined, healthy.id);
      return (
        <ManagerNavigation
          {...props}
          route={{ kind: 'agent', agentId: AGENT_DETAIL.id }}
          navigation={navigation}
          currentAgent={changed ? { ...AGENT_DETAIL, updatedAt } : AGENT_DETAIL}
        />
      );
    }

    const siblingReads = () => readSandbox.mock.calls.filter(([id]) => id === sibling.id).length;
    const view = render(<Reader />);
    const workingLabel = status === undefined ? /Agent one.*Working/ : /Agent one/;
    await screen.findByRole('treeitem', { name: workingLabel });
    expect(siblingReads()).toBe(1);
    expect(listSandboxes).toHaveBeenCalledOnce();

    view.rerender(<Reader changed />);
    await waitFor(() => expect(readWorkspace).toHaveBeenCalledTimes(2));
    expect(screen.getByRole('treeitem', { name: workingLabel })).toBeVisible();
    await act(async () =>
      completion.resolve({
        ...current,
        agents: [{ ...working, updatedAt, taskStatus: 'completed' }],
      }),
    );
    expect(listSandboxes).toHaveBeenCalledTimes(2);
    expect.soft(siblingReads()).toBe(status === undefined ? 2 : 1);

    if (status !== undefined) {
      refusal = undefined;
      fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
      await waitFor(() => expect(screen.queryByRole('button', { name: 'Try again' })).toBeNull());
      expect(siblingReads()).toBe(2);
    }
    expect(screen.getByRole('treeitem', { name: /Agent one.*Turn ended/ })).toBeVisible();
  },
);

it('lists Agents without Sandbox or Workspace groups, most recently active first', () => {
  const [item] = navigationFixture();
  if (item === undefined) throw new Error('fixture');
  const [workspace] = item.workspaces;
  if (workspace === undefined) throw new Error('fixture');
  const older = {
    ...workspace.agents[0]!,
    id: 'agt_old',
    title: 'Older',
    updatedAt: '2026-09-01T00:00:00Z',
  };
  const newer = {
    ...workspace.agents[0]!,
    id: 'agt_new',
    title: 'Newer',
    updatedAt: '2026-09-07T00:00:00Z',
  };
  const quiet = {
    ...workspace,
    id: 'wsp_quiet',
    name: 'quiet-workspace',
    agents: [
      {
        ...workspace.agents[0]!,
        id: 'agt_quiet',
        title: 'Quiet',
        workspaceId: 'wsp_quiet',
        updatedAt: '2026-08-01T00:00:00Z',
      },
    ],
  };
  render(
    <ManagerNavigation
      {...props}
      navigation={{
        status: 'ready',
        items: [{ ...item, workspaces: [quiet, { ...workspace, agents: [older, newer] }] }],
        ...refreshActions,
      }}
    />,
  );
  const agents = screen.getByRole('tree', { name: 'Personal Agents' });
  expect(screen.queryByRole('group', { name: 'Atlas' })).not.toBeInTheDocument();
  expect(screen.queryByText('Atlas')).not.toBeInTheDocument();
  expect(screen.queryByText('chrono-bot')).not.toBeInTheDocument();
  expect(screen.queryByText('quiet-workspace')).not.toBeInTheDocument();
  expect([...agents.querySelectorAll('[role="treeitem"]')].map((row) => row.textContent)).toEqual([
    expect.stringContaining('Newer'),
    expect.stringContaining('Older'),
    expect.stringContaining('Quiet'),
  ]);
});

it('clears status and scope together and names the scope in the summary', async () => {
  const onScope = vi.fn();
  render(
    <ManagerNavigation
      {...props}
      client={{} as never}
      scope="shared"
      onScope={onScope}
      navigation={{ status: 'ready', items: navigationFixture(), ...refreshActions }}
    />,
  );
  const user = userEvent.setup();
  const summary = () => document.querySelector('.navigation-filters__summary');
  const filter = screen.getByRole('button', { name: 'Filter' });
  // Only the non-default part is named; the default status is not restated.
  expect(summary()).toHaveTextContent(/^Shared$/);
  expect(filter).toHaveAccessibleDescription('Shared');
  expect(filter.querySelector('.navigation-filters__dot')).not.toBeNull();
  await user.click(filter);
  expect(screen.getByRole('group', { name: 'Navigation filters' })).toBeVisible();
  await chooseOption(user, 'Agent status filter', 'Working');
  expect(summary()).toHaveTextContent(/^Shared · Working$/);
  await user.click(screen.getByRole('button', { name: 'Clear filters' }));
  expect(onScope).toHaveBeenCalledWith('');
  expect(summary()).toHaveTextContent(/^Shared$/);
});

it('keeps task rows and their action menus operable by keyboard', async () => {
  const onAction = vi.fn();
  const onNavigate = vi.fn();
  render(
    <ManagerNavigation
      {...props}
      route={{ kind: 'agent', agentId: 'agt_1' }}
      permissions={{ ...permissions, stopAgent: true }}
      onAction={onAction}
      onNavigate={onNavigate}
      navigation={{
        status: 'ready',
        items: navigationFixture('active', 'working'),
        ...refreshActions,
      }}
    />,
  );
  const user = userEvent.setup();
  const row = screen.getByRole('treeitem', { name: /^Agent one,\s*Working/ });
  expect(row).toHaveAttribute('aria-selected', 'true');
  row.focus();
  await user.keyboard('{Enter}');
  expect(onNavigate).toHaveBeenCalledWith({ kind: 'agent', agentId: 'agt_1' });
  const options = screen.getByRole('button', { name: 'Options for Agent one' });
  expect(options).toHaveAttribute('tabindex', '-1');
  await user.keyboard('{Shift>}{F10}{/Shift}');
  await user.click(await screen.findByRole('menuitem', { name: 'Stop' }));
  expect(onAction).toHaveBeenCalledWith({ kind: 'stop_agent', agentId: 'agt_1' });
});

it('uses one accessible view control and closes task filters on entry to Environments', async () => {
  render(
    <ManagerNavigation
      {...props}
      route={{ kind: 'agent', agentId: 'agt_1' }}
      navigation={{ status: 'ready', items: navigationFixture(), ...refreshActions }}
    />,
  );
  const user = userEvent.setup();
  const task = screen.getByRole('treeitem', { name: /Agent one/ });
  task.focus();
  const filter = screen.getByRole('button', { name: 'Filter' });
  filter.focus();
  await user.keyboard('{Enter}');
  const panel = screen.getByRole('group', { name: 'Navigation filters' });
  expect(panel).toBeVisible();
  expect(screen.queryByRole('menu', { name: 'Navigation filters' })).not.toBeInTheDocument();
  expect(filter).not.toHaveAttribute('aria-haspopup');
  const picker = screen.getByRole('button', { name: 'Agent status filter' });
  await user.tab();
  expect(picker).toHaveFocus();
  await chooseOption(user, 'Agent status filter', 'Working');
  expect(panel).toBeVisible();
  expect(filter).toHaveAttribute('aria-expanded', 'true');
  expect(screen.getByRole('button', { name: 'Clear filters' })).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Clear filters' }));
  expect(panel).toBeVisible();
  expect(picker).toHaveTextContent('All statuses');
  expect(document.activeElement).not.toBe(document.body);
  expect(picker).toHaveFocus();
  await user.tab({ shift: true });
  expect(filter).toHaveFocus();
  await user.tab({ shift: true });
  const environments = screen.getByRole('button', { name: 'Environments', pressed: false });
  const tasks = screen.getByRole('button', { name: 'Tasks', pressed: true });
  expect(environments).toHaveFocus();
  expect(environments.parentElement).toBe(screen.getByRole('group', { name: 'Navigation view' }));
  await user.keyboard('{Enter}');
  expect(environments).toHaveFocus();
  expect(environments).toHaveAttribute('aria-pressed', 'true');
  expect(tasks).toHaveAttribute('aria-pressed', 'false');
  expect(filter).toHaveAttribute('aria-expanded', 'false');
  expect(panel).not.toBeVisible();
  expect(screen.queryByRole('button', { name: 'Sandbox status filter' })).not.toBeInTheDocument();
  await user.tab({ shift: true });
  expect(tasks).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(tasks).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByRole('treeitem', { name: /Agent one/ })).toHaveFocus();
  expect(filter).toHaveAttribute('aria-expanded', 'false');
  await expandNavigationFilters(user);
  expect(screen.getByRole('button', { name: 'Agent status filter' })).toHaveTextContent(
    'All statuses',
  );
  expect(screen.getByRole('button', { name: 'Environments' })).toBeVisible();
});

it('opens the sole Environments destination from Home and restores the focused task', async () => {
  const navigationRef = createRef<EnvironmentNavigationHandle>();
  render(
    <ManagerNavigation
      {...props}
      ref={navigationRef}
      route={{ kind: 'agent', agentId: 'agt_1' }}
      navigation={{ status: 'ready', items: navigationFixture(), ...refreshActions }}
    />,
  );
  const user = userEvent.setup();
  const task = screen.getByRole('treeitem', { name: /Agent one/ });
  task.focus();
  act(() => navigationRef.current!.openEnvironments({ scope: 'personal' }));
  expect(screen.getAllByRole('button', { name: 'Environments' })).toHaveLength(1);
  expect(screen.getByRole('button', { name: 'Environments', pressed: true })).toHaveFocus();
  expect(screen.queryByRole('menu', { name: 'Navigation settings' })).not.toBeInTheDocument();
  await user.tab({ shift: true });
  await user.keyboard('{Enter}');
  expect(screen.getByRole('treeitem', { name: /Agent one/ })).toHaveFocus();
  expect(screen.queryByRole('button', { name: 'Settings' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Manage environments' })).not.toBeInTheDocument();
});

it('consumes the personal Sandbox handoff only while the destination is mounted', async () => {
  const takeHandoff = vi.fn().mockReturnValueOnce(true).mockReturnValue(false);
  const mount = () =>
    render(
      <PersonalSandboxHandoff value={takeHandoff}>
        <ManagerNavigation
          {...props}
          authEpoch={2}
          navigation={{ status: 'ready', items: navigationFixture(), ...refreshActions }}
        />
      </PersonalSandboxHandoff>,
    );
  mount().unmount();
  await act(async () => {});
  expect(takeHandoff).not.toHaveBeenCalled();

  mount();
  await act(async () => {});
  expect(takeHandoff).toHaveBeenCalledWith(props.viewerId, 2);
  expect(screen.getByRole('button', { name: 'Environments', pressed: true })).toHaveFocus();
});

it('shows failed task artwork without a colour dot, with or without a Sandbox colour', () => {
  const items = navigationFixture('active', 'failed').map((item) => ({
    ...item,
    sandbox: { ...item.sandbox, color: '#62d079' },
  }));
  const draw = (records: TreeProps['items']) => (
    <ManagerNavigation
      {...props}
      navigation={{ status: 'ready', items: records, ...refreshActions }}
    />
  );
  const view = render(draw(items));
  const row = () => screen.getByRole('treeitem', { name: /^Agent one, Failed/ });
  expect(row().querySelector('img')?.getAttribute('src')).toContain('/failed/poster-');
  expect(row().querySelector('.tree-row__signal-color')).toBeNull();
  view.rerender(
    draw(items.map((item) => ({ ...item, sandbox: { ...item.sandbox, color: undefined } }))),
  );
  expect(row().querySelector('.tree-row__signal-color')).toBeNull();
});

it('refreshes facts on visible view changes and leaves settled trees idle', async () => {
  vi.useFakeTimers();
  const provenance = vi.fn(async (id: string) => ({
    agent_id: id,
    created_at: '2026-09-06T00:00:00Z',
    creation_origin: 'manual' as const,
  }));
  const channel = vi.fn(async () =>
    Response.json({
      agent_id: 'agt_1',
      channel_usage: {
        active: false,
        has_history: false,
        first_used_at: null,
        last_used_at: null,
      },
    }),
  );
  const resources = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) =>
      new URL(String(input)).pathname.endsWith('/channel-usage')
        ? channel()
        : Response.json({ items: [] }),
  });
  const client = { ...unavailableClient, readAgentProvenance: provenance };
  const view = render(
    <CmaClientProvider client={client}>
      <ManagerNavigation
        {...props}
        client={resources}
        navigation={{ status: 'ready', items: navigationFixture(), ...refreshActions }}
      />
    </CmaClientProvider>,
  );
  try {
    await act(async () => {});
    expect(channel).toHaveBeenCalledOnce();
    expect(provenance).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole('button', { name: 'Environments' }));
    await act(async () => {});
    expect(channel).toHaveBeenCalledTimes(2);
    fireEvent.click(screen.getByRole('button', { name: 'Tasks' }));
    await act(async () => {});
    expect(channel).toHaveBeenCalledTimes(3);
    await act(() => vi.advanceTimersByTimeAsync(120000));
    expect(channel).toHaveBeenCalledTimes(3);
    expect(provenance).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole('button', { name: 'Environments' }));
    await act(async () => {});
    expect(channel).toHaveBeenCalledTimes(4);
    expect(provenance).toHaveBeenCalledOnce();
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
