import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { ApiError } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import type { CmaWebClient } from '../api/client';
import type { TreePermissions } from '../shell/Tree';
import { agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { OwnerWorkspacePage } from './OwnerWorkspacePage';

const permissions: TreePermissions = {
  createWorkspace: true,
  createAgent: true,
  pauseSandbox: true,
  deleteSandbox: true,
  removeWorkspace: true,
  stopAgent: true,
  deleteAgent: true,
  exportHistory: true,
};

afterEach(() => {
  vi.useRealTimers();
});

const headerBadge = (word: string) =>
  within(screen.getByRole('heading', { level: 1 }).closest('header')!).getByText(word);

function show(
  client: CmaWebClient = agentClient(),
  onAction = vi.fn(),
  onNavigate = vi.fn(),
  busy = false,
) {
  return render(
    <OwnerWorkspacePage
      client={client}
      workspaceId="wsp_1"
      revision={0}
      permissions={permissions}
      busy={busy}
      onAction={onAction}
      onNavigate={onNavigate}
    />,
  );
}

function openMore() {
  fireEvent.click(screen.getByRole('button', { name: 'More actions' }));
}

it('places the Workspace in its Sandbox and states its facts', async () => {
  const onNavigate = vi.fn();
  show(agentClient(), vi.fn(), onNavigate);
  expect(await screen.findByRole('heading', { level: 1, name: 'chrono-bot' })).toBeInTheDocument();
  const crumbs = within(screen.getByRole('navigation', { name: 'Breadcrumb' }));
  const sandbox = crumbs.getByRole('link', { name: 'Atlas' });
  expect(sandbox).toHaveAttribute('href', '/sandboxes/sbx_1');
  fireEvent.click(sandbox);
  expect(onNavigate).toHaveBeenCalledWith({ kind: 'sandbox', sandboxId: 'sbx_1' });
  expect(crumbs.getByText('chrono-bot')).toHaveAttribute('aria-current', 'page');
  expect(headerBadge('Ready')).toBeVisible();
  const fact = (label: string) => screen.getByText(label).parentElement?.querySelector('dd');
  expect(fact('Path')).toHaveTextContent('/workspaces/chrono-bot');
  expect(within(fact('Source')!).getByRole('link')).toHaveAttribute(
    'href',
    'https://example.test/chrono-bot.git',
  );
  expect(fact('Branch or ref')).toHaveTextContent('Default branch');
  expect(fact('Resolved commit')).toHaveTextContent('abc123');
  // The tab is named in an effect after the heading paints.
  await waitFor(() => expect(document.title).toBe('ChronoAI Managed Agent (CMA)'));
});

it('pairs each Agent with its Worktree', async () => {
  show();
  const list = await screen.findByRole('region', { name: 'Agent list' });
  expect(list).toHaveAttribute('tabindex', '0');
  const table = within(list).getByRole('table', { name: 'Agent list' });
  const [, row] = within(table).getAllByRole('row');
  const agent = within(row!).getByRole('rowheader', { name: 'Agent one' });
  expect(within(agent).getByRole('link', { name: 'Agent one' })).toHaveAttribute(
    'href',
    '/agents/agt_1',
  );
  expect(within(row!).getByText('agent/one')).toHaveAttribute('title', 'agent-one');
  expect(within(row!).getAllByText('Ready')).toHaveLength(2);
});

it('starts an Agent in this Workspace and deletes it from More actions', async () => {
  const onAction = vi.fn();
  show(agentClient(), onAction);
  fireEvent.click(await screen.findByRole('button', { name: 'New agent in this Workspace' }));
  openMore();
  fireEvent.click(screen.getByRole('menuitem', { name: 'Delete workspace' }));
  expect(onAction.mock.calls).toEqual([
    [{ kind: 'new_agent', workspaceId: 'wsp_1', workspaceLabel: 'chrono-bot' }],
    [{ kind: 'remove_workspace', workspaceId: 'wsp_1' }],
  ]);
});

it('allows deleting a ready Workspace while the Sandbox is paused and holds creation with its reason', async () => {
  const onAction = vi.fn();
  show(agentClient({ readSandbox: async () => sandboxFixture('paused') }), onAction);
  const create = await screen.findByRole('button', { name: 'New agent in this Workspace' });
  expect(create).toBeDisabled();
  expect(create).toHaveAccessibleDescription(
    'Agents and Workspaces can start when the Sandbox is active.',
  );
  expect(screen.getByText(/This Sandbox is paused/)).toBeInTheDocument();
  expect(headerBadge('Paused')).toBeVisible();
  openMore();
  const remove = screen.getByRole('menuitem', { name: 'Delete workspace' });
  expect(remove).toHaveAttribute('aria-disabled', 'false');
  expect(remove).not.toHaveTextContent(
    'Agents and Workspaces can start when the Sandbox is active.',
  );
  fireEvent.click(remove);
  expect(onAction).toHaveBeenCalledExactlyOnceWith({
    kind: 'remove_workspace',
    workspaceId: 'wsp_1',
  });
});

it.each([
  [
    'a rotating Sandbox',
    sandboxFixture('rotating'),
    workspaceFixture(),
    false,
    'Wait for the Sandbox runtime update to finish.',
  ],
  [
    'a Sandbox capturing a checkpoint',
    {
      ...sandboxFixture('active'),
      lifecycle: {
        ...sandboxFixture('active').lifecycle!,
        pause: { allowed: false, reason: 'checkpoint_in_progress' as const },
      },
    },
    workspaceFixture(),
    false,
    'Wait for the Sandbox to finish saving.',
  ],
  [
    'a paused Sandbox starting resume',
    {
      ...sandboxFixture('paused'),
      lifecycle: {
        ...sandboxFixture('paused').lifecycle!,
        operation: {
          opId: 'revive-observed',
          opKind: 'revive_sandbox',
          phase: 'executing',
        },
      },
    },
    workspaceFixture(),
    false,
    'Wait for the current Sandbox operation to finish.',
  ],
  [
    'a pausing Sandbox',
    sandboxFixture('pausing'),
    workspaceFixture(),
    false,
    'Wait for the current Sandbox operation to finish.',
  ],
  [
    'a retiring Sandbox',
    sandboxFixture('retiring'),
    workspaceFixture(),
    false,
    'The Sandbox is being deleted.',
  ],
  [
    'a retired Sandbox',
    sandboxFixture('retired'),
    workspaceFixture(),
    false,
    'The Sandbox has been deleted.',
  ],
  [
    'a Workspace already removing',
    sandboxFixture('paused'),
    { ...workspaceFixture(), status: 'removing' as const },
    false,
    'Deletion is already in progress.',
  ],
  [
    'a Workspace already removed',
    sandboxFixture('paused'),
    { ...workspaceFixture(), status: 'removed' as const },
    false,
    'This Workspace has been deleted.',
  ],
  [
    'another pending Sandbox action',
    sandboxFixture('paused'),
    workspaceFixture(),
    true,
    'Wait for the current Sandbox operation to finish.',
  ],
] as const)(
  'disables Delete workspace with an action-specific reason for %s',
  async (_label, sandbox, workspace, busy, reason) => {
    const onAction = vi.fn();
    show(
      agentClient({
        readSandbox: async () => sandbox,
        readWorkspace: async () => workspace,
      }),
      onAction,
      vi.fn(),
      busy,
    );
    await screen.findByRole('heading', { level: 1, name: 'chrono-bot' });
    openMore();
    const remove = screen.getByRole('menuitem', { name: /^Delete workspace/ });
    expect(remove).toHaveAttribute('aria-disabled', 'true');
    expect(remove).toHaveTextContent(reason);
    expect(remove).not.toHaveTextContent(
      'Agents and Workspaces can start when the Sandbox is active.',
    );
    fireEvent.click(remove);
    expect(onAction).not.toHaveBeenCalled();
  },
);

it('describes an empty-directory Workspace without inventing a source', async () => {
  show(
    agentClient({
      readWorkspace: async () => ({
        ...workspaceFixture(),
        source: { type: 'empty' },
        resolvedCommit: undefined,
        agents: [],
        worktrees: [],
      }),
    }),
  );
  await screen.findByRole('heading', { level: 1, name: 'chrono-bot' });
  expect(screen.getByText('Empty directory')).toBeInTheDocument();
  expect(screen.getByText('None')).toBeInTheDocument();
  expect(screen.getByText('Not reported')).toBeInTheDocument();
  expect(screen.getByText('No agents')).toBeInTheDocument();
});

it('never turns a non-web source address into a link', async () => {
  show(
    agentClient({
      readWorkspace: async () => ({
        ...workspaceFixture(),
        source: { type: 'git_repository', url: 'javascript:alert(1)', reference: 'main' },
      }),
    }),
  );
  await screen.findByRole('heading', { level: 1, name: 'chrono-bot' });
  expect(screen.getByText('javascript:alert(1)').closest('a')).toBeNull();
  expect(screen.getByText('main')).toBeInTheDocument();
});

it('reports a failed Workspace as an error with its remediation', async () => {
  show(
    agentClient({
      readWorkspace: async () => ({
        ...workspaceFixture(),
        status: 'failed',
        failure: { class: 'clone_failed', detail: 'internal', remediation: 'Check the URL.' },
      }),
    }),
  );
  const alert = await screen.findByRole('alert');
  expect(alert).toHaveTextContent('This Workspace needs attention.');
  expect(alert).toHaveTextContent('Check the URL.');
  expect(screen.queryByText('internal')).not.toBeInTheDocument();
});

it('keeps content through a transient failure and gives way only to a refusal', async () => {
  vi.useFakeTimers();
  const readWorkspace = vi
    .fn()
    .mockResolvedValueOnce(workspaceFixture())
    .mockRejectedValueOnce(new TypeError('offline'))
    .mockRejectedValueOnce(new ApiError(404, 'Workspace not found'));
  const client = agentClient({ readWorkspace });
  const draw = (revision: number) => (
    <OwnerWorkspacePage
      client={client}
      workspaceId="wsp_1"
      revision={revision}
      permissions={permissions}
      busy={false}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />
  );
  const view = render(draw(0));
  await act(async () => {});
  expect(screen.getByRole('heading', { level: 1, name: 'chrono-bot' })).toBeInTheDocument();
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(readWorkspace).toHaveBeenCalledOnce();
  view.rerender(draw(1));
  await act(async () => {});
  expect(readWorkspace).toHaveBeenCalledTimes(2);
  expect(screen.getByRole('alert')).toHaveTextContent('Reconnecting');
  expect(screen.getByRole('heading', { level: 1, name: 'chrono-bot' })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'New agent in this Workspace' })).toBeDisabled();
  openMore();
  const remove = screen.getByRole('menuitem', { name: /^Delete workspace/ });
  expect(remove).toHaveAttribute('aria-disabled', 'true');
  expect(remove).toHaveTextContent('Checking the current Sandbox status.');
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(screen.getByRole('heading', { name: 'Workspace unavailable' })).toBeInTheDocument();
  expect(readWorkspace).toHaveBeenCalledTimes(3);
});

it('refuses a Workspace read that names another resource', async () => {
  const readSandbox = vi.fn(async () => sandboxFixture());
  show(
    agentClient({
      readWorkspace: async () => ({ ...workspaceFixture(), id: 'wsp_other' }),
      readSandbox,
    }),
  );
  expect(await screen.findByRole('heading', { name: 'Workspace unavailable' })).toBeInTheDocument();
  expect(
    screen.getByText('We couldn’t verify this workspace. Open it again from Environments.'),
  ).toBeVisible();
  expect(screen.queryByRole('heading', { name: 'chrono-bot' })).not.toBeInTheDocument();
  expect(readSandbox).not.toHaveBeenCalled();
});

it('rechecks a refused Sandbox parent when the user retries the Workspace', async () => {
  const readSandbox = vi
    .fn<CmaWebClient['readSandbox']>()
    .mockRejectedValueOnce(new ApiError(403, 'Synthetic refusal'))
    .mockResolvedValue(sandboxFixture());
  const readWorkspace = vi
    .fn<CmaWebClient['readWorkspace']>()
    .mockResolvedValue(workspaceFixture());
  show(agentClient({ readWorkspace, readSandbox }));
  expect(await screen.findByRole('heading', { name: 'Workspace unavailable' })).toBeVisible();
  expect(readSandbox.mock.calls.map(([id]) => id)).toEqual(['sbx_1']);
  fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
  expect(await screen.findByRole('heading', { name: 'chrono-bot' })).toBeVisible();
  expect(readWorkspace.mock.calls.map(([id]) => id)).toEqual(['wsp_1', 'wsp_1']);
  expect(readSandbox.mock.calls.map(([id]) => id)).toEqual(['sbx_1', 'sbx_1']);
  expect(screen.getByRole('link', { name: 'Atlas' })).toHaveAttribute('href', '/sandboxes/sbx_1');
});
