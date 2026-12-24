import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { agentClient, AGENT_DETAIL } from '../test/agent';
import { SandboxMachine } from './SandboxMachine';
import { SandboxWorkspaces } from './SandboxWorkspaces';
import { ReferenceProvider } from '../profiles/ReferenceLink';
import { referenceClient } from '../test/references';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
const permissions = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: false,
  deleteSandbox: false,
  removeWorkspace: false,
  stopAgent: false,
  deleteAgent: false,
  exportHistory: false,
};

it('shows the empty Workspace guidance after the list is confirmed', () => {
  const sandbox = sandboxFixture();
  const empty = { ...sandbox, workspaces: [] };
  const draw = (detail: typeof sandbox, loaded: boolean) => (
    <SandboxWorkspaces
      onWorkspaceCreated={vi.fn()}
      sandbox={detail}
      contents={loaded ? { workspaces: [], agents: [], failed: false } : undefined}
      permissions={permissions}
      onRetry={vi.fn()}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />
  );

  const view = render(draw(empty, false));
  expect(screen.getByRole('status', { name: 'Loading workspaces' })).toBeVisible();
  expect(screen.queryByText('No workspaces yet')).not.toBeInTheDocument();

  view.rerender(draw(empty, true));
  const list = within(screen.getByRole('region', { name: 'Workspace list' }));
  expect(list.getByText('No workspaces yet')).toBeVisible();
  expect(list.getByText('Workspaces in this environment will appear here.')).toBeVisible();
  expect(screen.queryByRole('status', { name: 'Loading workspaces' })).not.toBeInTheDocument();

  view.rerender(draw(sandbox, true));
  expect(screen.getByRole('status', { name: 'Loading workspaces' })).toBeVisible();
  expect(screen.queryByText('No workspaces yet')).not.toBeInTheDocument();
});

it('announces a failed workspace list once while keeping each unresolved row visible', () => {
  const sandbox = sandboxFixture();
  const onRetry = vi.fn();
  render(
    <SandboxWorkspaces
      onWorkspaceCreated={vi.fn()}
      sandbox={{
        ...sandbox,
        workspaces: [...sandbox.workspaces, { ...workspaceFixture(), id: 'wks_other' }],
      }}
      contents={{ workspaces: [], agents: [], failed: true }}
      permissions={permissions}
      onRetry={onRetry}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );
  const list = within(screen.getByRole('region', { name: 'Workspace list' }));
  expect(list.getByText('A current workspace list is unavailable.')).toBeVisible();
  expect(list.getByText('Details unavailable.')).toBeVisible();
  expect(list.getAllByRole('status')).toHaveLength(1);
  expect(list.getByRole('status')).toHaveAttribute('aria-live', 'polite');
  expect(list.getByRole('status')).toHaveTextContent('A current workspace list is unavailable.');
  fireEvent.click(list.getByRole('button', { name: 'Retry loading workspaces' }));
  expect(onRetry).toHaveBeenCalledOnce();
});

it('keeps resource reads and repository snapshot facts on Machine without exposing internal IDs', async () => {
  const readAgentResources = vi.fn(() => new Promise<never>(() => {}));
  const client = agentClient({ readAgentResources });
  const sandbox = { ...sandboxFixture(), runtimeVersion: 'runtime', nyxidServices: ['github'] };
  const contents = {
    agents: [AGENT_DETAIL],
    workspaces: [
      {
        ...workspaceFixture(),
        resolvedCommit: 'b'.repeat(40),
        source: {
          type: 'repository_snapshot' as const,
          url: 'https://example.test/project.git',
          reference: 'proof/fixed',
          source_commit: 'a'.repeat(40),
        },
      },
    ],
    failed: false,
  };
  const draw = (visible: boolean) => (
    <CmaClientProvider client={client} profiles={referenceClient()}>
      <ReferenceProvider onNavigate={vi.fn()}>
        <SandboxMachine
          sandbox={sandbox}
          contents={contents}
          settingsLoaded
          onRetry={vi.fn()}
          visible={visible}
          busy={false}
          directories={
            <SandboxWorkspaces
              onWorkspaceCreated={vi.fn()}
              sandbox={sandbox}
              contents={contents}
              permissions={permissions}
              onRetry={vi.fn()}
              onAction={vi.fn()}
              onNavigate={vi.fn()}
            />
          }
        />
      </ReferenceProvider>
    </CmaClientProvider>
  );
  const view = render(draw(false));
  await act(async () => {});
  expect(readAgentResources).not.toHaveBeenCalled();
  view.rerender(draw(true));
  expect(screen.queryByText(sandbox.id)).not.toBeInTheDocument();
  expect(screen.queryByRole('heading', { name: 'Agent key' })).not.toBeInTheDocument();
  expect(screen.queryByRole('heading', { name: 'Required services' })).not.toBeInTheDocument();
  const workspaces = within(screen.getByRole('region', { name: 'Workspace list' }));
  fireEvent.click(workspaces.getByText('Repository details'));
  expect(workspaces.getByText('https://example.test/project.git')).toBeVisible();
  expect(workspaces.getByText('Branch or tag')).toBeVisible();
  expect(workspaces.getByText('proof/fixed')).toBeVisible();
  expect(workspaces.getByText('Source version')).toBeVisible();
  expect(workspaces.getByText('Checked-out version')).toBeVisible();
  expect(workspaces.getAllByText('Version ready')).toHaveLength(2);
  expect(workspaces.queryByText('a'.repeat(40))).not.toBeInTheDocument();
  expect(workspaces.queryByText('b'.repeat(40))).not.toBeInTheDocument();
  await waitFor(() => expect(readAgentResources).toHaveBeenCalled());
});

it('reads live resources only after a stale Machine view becomes fresh', async () => {
  const readAgentResources = vi.fn(() => new Promise<never>(() => {}));
  const client = agentClient({ readAgentResources });
  const sandbox = sandboxFixture();
  const contents = { agents: [AGENT_DETAIL], workspaces: [workspaceFixture()], failed: false };

  const draw = (stale: boolean) => (
    <CmaClientProvider client={client} profiles={referenceClient()}>
      <SandboxMachine
        sandbox={sandbox}
        contents={contents}
        settingsLoaded
        onRetry={vi.fn()}
        visible
        stale={stale}
        busy={false}
        directories={null}
      />
    </CmaClientProvider>
  );

  const view = render(draw(true));
  await act(async () => {});
  expect(readAgentResources).not.toHaveBeenCalled();

  view.rerender(draw(false));
  await waitFor(() => expect(readAgentResources).toHaveBeenCalled());
});

it.each([
  ['shows the resolved checkout', 'c'.repeat(40)],
  ['shows only URL and ref when the checkout is unresolved', undefined],
])('%s for an ordinary Git workspace', (_scenario, resolvedCommit) => {
  const url = 'https://example.test/project.git';
  const workspaces = [
    {
      ...workspaceFixture(),
      source: { type: 'git_repository' as const, url, reference: 'proof/head' },
      resolvedCommit,
    },
  ];
  render(
    <SandboxWorkspaces
      onWorkspaceCreated={vi.fn()}
      sandbox={sandboxFixture()}
      contents={{ workspaces, agents: [], failed: false }}
      permissions={permissions}
      onRetry={vi.fn()}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByText('Repository details'));
  expect(screen.getByText(url)).toBeVisible();
  expect(screen.getByText('proof/head')).toBeVisible();
  if (resolvedCommit) {
    expect(screen.getByText('Version ready')).toBeVisible();
    expect(screen.queryByText(resolvedCommit)).not.toBeInTheDocument();
  } else expect(screen.queryByText('Checked-out version')).not.toBeInTheDocument();
});

it('keeps encoded internal references out of repository details', () => {
  const encodedId = '%61'.repeat(32);
  const url = `https://example.test/${encodedId}/project.git`;
  const workspaces = [{ ...workspaceFixture(), source: { type: 'git_repository' as const, url } }];
  render(
    <SandboxWorkspaces
      onWorkspaceCreated={vi.fn()}
      sandbox={sandboxFixture()}
      contents={{ workspaces, agents: [], failed: false }}
      permissions={permissions}
      onRetry={vi.fn()}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );

  fireEvent.click(screen.getByText('Repository details'));
  expect(screen.getByText('Repository unavailable')).toBeVisible();
  expect(screen.queryByText(url)).not.toBeInTheDocument();
});
