import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { accessRequests } from '../agent/accessRequests';
import type { SandboxDetail, WorkspaceDetail } from '../api/types';
import type { AgentAccessRequest } from '../agent/accessRequests';
import { CmaClientProvider } from '../api/context';
import { deferred } from '../data/testing/deferred.test-support';
import type { TreePermissions } from '../shell/Tree';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { SandboxPage } from './SandboxPage';
import { SandboxSections } from './SandboxSections';
import { DocumentTitleScope, useDocumentTitle } from '../ui/useDocumentTitle';
import shellStyles from '../ui/PageShell.module.css';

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
  window.history.replaceState(null, '', '/');
});

function page(
  readSandbox: () => Promise<SandboxDetail> = async () => sandboxFixture(),
  overrides: Parameters<typeof agentClient>[0] = {},
) {
  return render(
    <SandboxPage
      client={agentClient({ readSandbox, ...overrides })}
      sandboxId="sbx_1"
      revision={0}
      permissions={permissions}
      busy={false}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );
}

it('reapproves the exact current tools using the same idempotency key after a lost reply', async () => {
  const services = ['drive', 'calendar'];
  const response = {
    id: 'aar_renewed',
    agent_id: 'agt_approval',
    status: 'applying',
    services,
    reason: 'Tool approval',
  } as const satisfies AgentAccessRequest;
  const replace = vi
    .spyOn(accessRequests, 'replace')
    .mockRejectedValueOnce(new TypeError('reply lost'))
    .mockResolvedValueOnce(response);
  const list = vi.spyOn(accessRequests, 'list').mockResolvedValue([response]);
  try {
    render(
      <SandboxPage
        client={agentClient({
          readSandbox: async () => ({
            ...sandboxFixture(),
            owner: 'owner',
            credentialRenewalRequiresApproval: true,
            credentialRenewalAgentId: 'agt_approval',
            credentialRenewalExpiresAt: '2027-01-29T12:00:00Z',
            nyxidServices: services,
          }),
        })}
        sandboxId="sbx_1"
        viewerId="owner"
        revision={0}
        permissions={permissions}
        busy={false}
        onAction={vi.fn()}
        onNavigate={vi.fn()}
      />,
    );
    const button = await screen.findByRole('button', { name: 'Approve again' });
    fireEvent.click(button);
    expect(
      await screen.findByText('The approval could not be confirmed. Try again.'),
    ).toBeVisible();
    fireEvent.click(button);
    await waitFor(() => expect(replace).toHaveBeenCalledTimes(2));
    const key = replace.mock.calls[0]?.[3];
    expect(key).toBeTruthy();
    expect(replace.mock.calls.map((call) => call.slice(0, 4))).toEqual([
      ['agt_approval', ['drive', 'calendar'], ['drive', 'calendar'], key],
      ['agt_approval', ['drive', 'calendar'], ['drive', 'calendar'], key],
    ]);
    expect(await screen.findByText('Tool approval is being applied.')).toBeVisible();
  } finally {
    replace.mockRestore();
    list.mockRestore();
  }
});

it('uses the same header and scroller while the initial detail is pending', async () => {
  let resolveDetail: (detail: SandboxDetail) => void = () => {};
  page(() => new Promise((resolve) => (resolveDetail = resolve)));
  const heading = screen.getByRole('heading', { name: 'Sandbox' });
  const scroller = heading.closest(`.${shellStyles.pageShellScroll}`);
  const region = heading.closest('section');
  expect(scroller).toContainElement(heading);
  expect(region).toHaveAttribute('aria-busy', 'true');
  expect(screen.getByRole('button', { name: 'Try again' })).toBeDisabled();
  await act(async () => {});
  await act(async () => resolveDetail(sandboxFixture()));
  expect(screen.getByRole('heading', { name: 'Atlas' })).toBe(heading);
  expect(heading.closest(`.${shellStyles.pageShellScroll}`)).toBe(scroller);
  expect(heading.closest('section')).toBe(region);
  expect(region).not.toHaveAttribute('aria-busy');
});

it('opens the tab the URL names and keeps the selection in the query', async () => {
  window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=access');
  page();
  expect(await screen.findByRole('tab', { name: 'Tools & Skills' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.getByRole('heading', { name: 'Connected tools' })).toBeVisible();
  fireEvent.click(screen.getByRole('tab', { name: 'Machine' }));
  expect(window.location.search).toBe('?tab=machine');
  fireEvent.click(screen.getByRole('tab', { name: 'Overview' }));
  expect(window.location.pathname).toBe('/sandboxes/sbx_1');
  expect(window.location.search).toBe('');
});

it('opens Overview for an unknown tab and for a settled Sandbox without one', async () => {
  window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=billing');
  page();
  expect(await screen.findByRole('tab', { name: 'Overview' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.getByRole('heading', { name: 'Tasks' })).toBeVisible();
});

it('keeps Skills pending when a new Workspace supersedes a retained empty list', async () => {
  const workspaceResult = deferred<WorkspaceDetail>();
  const client = agentClient({
    readWorkspace: () => workspaceResult.promise,
    readAgentSkills: async () => ({ items: [], can_install: true, pending: false }),
  });
  const sandbox = { ...sandboxFixture(), owner: 'owner', nyxidServices: [] };
  const emptySandbox = {
    ...sandbox,
    workspaces: [],
    workspaceCount: 0,
    worktreeCount: 0,
    agentCount: 0,
  };
  const draw = (detail: SandboxDetail) => (
    <CmaClientProvider client={client}>
      <SandboxSections
        client={client}
        sandbox={detail}
        owner="owner"
        observedAt="2026-09-06T00:05:00Z"
        permissions={permissions}
        busy={false}
        stale={false}
        readEnabled
        selected="overview"
        onSelect={vi.fn()}
        onAction={vi.fn()}
        onNavigate={vi.fn()}
      />
    </CmaClientProvider>
  );
  const view = render(draw({ ...emptySandbox, revision: sandbox.revision - 1 }));
  const summary = within(screen.getByRole('region', { name: 'Tools & Skills' }));
  expect(await summary.findByText('No tools or skills yet')).toBeVisible();

  view.rerender(draw(sandbox));
  expect(summary.getByRole('status', { name: 'Loading skills' })).toBeVisible();
  expect(summary.queryByText('No tools or skills yet')).not.toBeInTheDocument();
  await act(async () => workspaceResult.resolve(workspaceFixture()));
  expect(await summary.findByText('No tools or skills yet')).toBeVisible();
  expect(screen.getByRole('link', { name: 'Agent one' })).toBeVisible();

  view.rerender(draw({ ...emptySandbox, revision: sandbox.revision + 1 }));
  expect(screen.queryByRole('link', { name: 'Agent one' })).not.toBeInTheDocument();
  expect(screen.getByText('No tasks yet')).toBeVisible();
});

it.each([
  { name: 'shows one Overview badge for a skill installed on two tasks', unavailable: false },
  { name: 'reports an incomplete Overview skills list as unavailable', unavailable: true },
])('$name', async ({ unavailable }) => {
  const workspace = workspaceFixture();
  const second = {
    ...AGENT_DETAIL,
    id: 'agt_2',
    title: 'Agent two',
    worktree: { ...AGENT_DETAIL.worktree, id: 'wkt_2' },
  };
  const shared = {
    id: 'fixture-skill-1',
    name: 'Review checklist',
    version: '1.0',
    status: 'installed',
    source: 'ornn',
  } as const;
  const other = { ...shared, id: 'fixture-skill-2', name: 'Planning tools' };
  const readAgentSkills = vi.fn(async (id: string) => ({
    items: unavailable ? [] : id === second.id ? [shared, other] : [shared],
    can_install: true,
    pending: false,
  }));
  const client = agentClient({
    readSandbox: async () => ({ ...sandboxFixture(), owner: 'owner' }),
    readWorkspace: async () => ({
      ...workspace,
      agents: [
        ...workspace.agents,
        { ...workspace.agents[0]!, id: second.id, worktreeId: second.worktree.id },
      ],
    }),
    readAgent: async (id) => {
      if (id !== second.id) return AGENT_DETAIL;
      if (unavailable) throw new Error('Synthetic Agent detail outage');
      return second;
    },
    readAgentSkills,
  });
  render(
    <CmaClientProvider client={client}>
      <SandboxSections
        client={client}
        sandbox={{ ...sandboxFixture(), owner: 'owner', nyxidServices: [] }}
        owner="owner"
        observedAt="2026-09-06T00:05:00Z"
        permissions={permissions}
        busy={false}
        stale={false}
        readEnabled
        selected="overview"
        onSelect={vi.fn()}
        onAction={vi.fn()}
        onNavigate={vi.fn()}
      />
    </CmaClientProvider>,
  );

  const overview = within(await screen.findByRole('tabpanel', { name: 'Overview' }));
  const skills = within(overview.getByRole('region', { name: 'Tools & Skills' }));
  if (unavailable) {
    expect(await skills.findByText('Installed skills not reported')).toBeVisible();
    await waitFor(() =>
      expect(readAgentSkills.mock.calls.map(([id]) => id)).toContain(AGENT_DETAIL.id),
    );
    expect(skills.queryByText('No tools or skills yet')).not.toBeInTheDocument();
    return;
  }
  expect(await skills.findByText('Planning tools')).toBeVisible();
  expect(skills.getAllByText('Review checklist', { exact: true })).toHaveLength(1);
});

it('keeps the environment identity across tabs without a duplicate status strip', async () => {
  const { container } = page();
  const tab = await screen.findByRole('tab', { name: 'Overview' });
  const heading = screen.getByRole('heading', { level: 1 });
  for (const name of ['Tools & Skills', 'Machine']) {
    fireEvent.click(screen.getByRole('tab', { name }));
    expect(screen.getByRole('tab', { name })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('heading', { level: 1 })).toBe(heading);
    expect(container.querySelector('[data-sandbox-alerts] .agent-mascot__artwork')).toBeNull();
  }
  fireEvent.click(tab);
  expect(tab).toHaveAttribute('aria-selected', 'true');
});

it('opens a Sandbox that is still being prepared on Overview with progress', async () => {
  page(async () => ({ ...sandboxFixture('provisioning'), workspaces: [] }));
  expect(await screen.findByRole('tab', { name: 'Overview' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.getByRole('region', { name: 'Sandbox progress' })).toBeVisible();
});

it('offers the recorded progress of a state from its alert', async () => {
  page(async () => sandboxFixture('paused'));
  const alert = await screen.findByText(/Your work is preserved/);
  const progress = screen.getByRole('button', { name: 'View progress' });
  progress.focus();
  fireEvent.click(progress);
  expect(screen.getByRole('tab', { name: 'Overview' })).toHaveAttribute('aria-selected', 'true');
  expect(screen.getByText('Paused', { selector: '#progress' })).toHaveFocus();
  expect(alert).toBeVisible();
  expect(screen.getByRole('region', { name: 'Sandbox progress' })).toBeVisible();
});

it('reports a failure once with guidance for its failure class', async () => {
  page(async () => ({
    ...sandboxFixture('failed'),
    failure: { class: 'install_failed', detail: 'Install failed.', remediation: 'Retry later.' },
  }));
  const alert = await screen.findByRole('alert');
  expect(alert).toHaveTextContent('Your sandbox needs attention.');
  expect(alert).toHaveTextContent('Review the install commands');
  expect(alert).not.toHaveTextContent('Retry later.');
  expect(screen.queryByText(/Review the recorded failure/)).not.toBeInTheDocument();
});

it('lists each Workspace with its path, source and a creation action of its own', async () => {
  page();
  fireEvent.click(await screen.findByRole('tab', { name: 'Machine' }));
  const row = await screen.findByRole('region', { name: 'Workspace list' });
  expect(within(row).getByRole('link', { name: '/workspaces/chrono-bot' })).toHaveAttribute(
    'href',
    '/workspaces/wsp_1',
  );
  expect(within(row).getByText('1 task')).toBeVisible();
  expect(within(row).getByText('https://example.test/chrono-bot.git')).not.toBeVisible();
  fireEvent.click(within(row).getByText('Repository details'));
  expect(within(row).getByText('https://example.test/chrono-bot.git')).toBeVisible();
  fireEvent.click(screen.getByRole('tab', { name: 'Overview' }));
  expect(await screen.findByRole('link', { name: 'Agent one' })).toHaveAttribute(
    'href',
    '/agents/agt_1',
  );
  fireEvent.click(screen.getByRole('tab', { name: 'Machine' }));
  expect(within(row).getByRole('button', { name: 'New agent in chrono-bot' })).toBeEnabled();
});

it('holds New agent here for a Workspace that is not ready', async () => {
  page(
    async () => ({
      ...sandboxFixture(),
      workspaces: [{ ...workspaceFixture(), status: 'preparing' }],
    }),
    { readWorkspace: async () => ({ ...workspaceFixture(), status: 'preparing' }) },
  );
  fireEvent.click(await screen.findByRole('tab', { name: 'Machine' }));
  const button = await screen.findByRole('button', { name: 'New agent in chrono-bot' });
  expect(button).toBeDisabled();
  expect(button).toHaveAccessibleDescription('The Workspace is not ready.');
});

it('normalizes legacy Activity and Workspaces links and focuses their destination', async () => {
  window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=activity');
  const first = page();
  const summary = await screen.findByText('Progress and history');
  expect(summary).toHaveFocus();
  expect(summary.parentElement).toHaveAttribute('open');
  expect(window.location.hash).toBe('#progress');
  expect(window.location.search).toBe('');
  first.unmount();

  window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=workspaces');
  page();
  expect(await screen.findByRole('tab', { name: 'Machine' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.getByRole('heading', { name: 'Workspaces' })).toHaveFocus();
  expect(window.location.search).toBe('?tab=machine');
  expect(window.location.hash).toBe('#workspaces');
});

it('uses the Sandbox name in the document title across sections', async () => {
  page();
  await screen.findByRole('heading', { level: 1, name: 'Atlas' });
  expect(document.title).toBe('Atlas · CMA');
  fireEvent.click(screen.getByRole('tab', { name: 'Tools & Skills' }));
  expect(document.title).toBe('Atlas · CMA');
});

it.each([true, false])(
  'refresh only repairs focus lost when View progress disappears (%s)',
  async (focused) => {
    const readSandbox = vi
      .fn<() => Promise<SandboxDetail>>()
      .mockResolvedValueOnce(sandboxFixture('reviving'))
      .mockResolvedValue(sandboxFixture());
    page(readSandbox);
    const progress = await screen.findByRole('button', { name: 'View progress' });
    const workspaces = screen.getByRole('tab', { name: 'Machine' });
    (focused ? progress : workspaces).focus();

    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    act(() => fireEvent(document, new Event('visibilitychange', { bubbles: true })));
    hidden.mockReturnValue(false);
    await act(async () => fireEvent(document, new Event('visibilitychange', { bubbles: true })));
    hidden.mockRestore();
    expect(progress).not.toBeInTheDocument();
    expect(focused ? screen.getByRole('heading', { level: 1 }) : workspaces).toHaveFocus();
    expect(screen.getByRole('tab', { name: 'Overview' })).toHaveAttribute('aria-selected', 'true');
  },
);

it('a retained hidden service cannot overwrite the current Sandbox title', async () => {
  function OtherService() {
    useDocumentTitle('Other resource', 'task');
    return null;
  }
  const client = agentClient();
  const tree = (sandboxVisible: boolean) => (
    <>
      <DocumentTitleScope visible={sandboxVisible}>
        <SandboxPage
          client={client}
          sandboxId="sbx_1"
          revision={0}
          permissions={permissions}
          busy={false}
          onAction={vi.fn()}
          onNavigate={vi.fn()}
        />
      </DocumentTitleScope>
      <DocumentTitleScope visible={!sandboxVisible}>
        <OtherService />
      </DocumentTitleScope>
    </>
  );
  const view = render(tree(true));
  await screen.findByRole('heading', { level: 1, name: 'Atlas' });
  expect(document.title).toBe('Atlas · CMA');
  view.rerender(tree(false));
  expect(document.title).toBe('Other resource · CMA');
  view.rerender(tree(true));
  expect(document.title).toBe('Atlas · CMA');
});
