import { act, render, screen, waitFor, within } from '@testing-library/react';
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

it('keeps identity, resource reads, scope and repository snapshot facts on Machine', async () => {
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
  expect(screen.getByText(sandbox.id)).toBeVisible();
  expect(screen.getByRole('heading', { name: 'Agent key' })).toBeVisible();
  expect(await screen.findByRole('link', { name: 'GitHub' })).toBeVisible();
  const workspaces = within(screen.getByRole('region', { name: 'Workspace list' }));
  expect(workspaces.getByText('https://example.test/project.git')).toBeVisible();
  expect(workspaces.getByText('Requested ref')).toBeVisible();
  expect(workspaces.getByText('proof/fixed')).toBeVisible();
  expect(workspaces.getByText('Source commit')).toBeVisible();
  expect(workspaces.getByText('a'.repeat(40))).toBeVisible();
  expect(workspaces.getByText('Checkout commit')).toBeVisible();
  expect(workspaces.getByText('b'.repeat(40))).toBeVisible();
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
      sandbox={sandboxFixture()}
      contents={{ workspaces, agents: [], failed: false }}
      permissions={permissions}
      onRetry={vi.fn()}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );
  const source = screen.getByRole('cell', { name: /^https:\/\/example\.test\/project\.git/ });
  expect(source).toHaveTextContent(
    resolvedCommit === undefined
      ? /^https:\/\/example\.test\/project\.git · proof\/head$/
      : `${url} · proof/head · ${resolvedCommit}`,
  );
});
