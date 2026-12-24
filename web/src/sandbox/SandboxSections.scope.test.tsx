import { useState } from 'react';
import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { connectionClient } from '../connections/client';
import { accessRequests } from '../agent/accessRequests';
import { deferred } from '../data/testing/deferred.test-support';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { referenceClient } from '../test/references';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { SandboxSections } from './SandboxSections';
import { ToastRegion } from '../ui/ToastRegion';
import type { SandboxTab } from './sandboxTabRoute';

afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

function Environment({
  client,
  revision,
}: {
  readonly client: ReturnType<typeof agentClient>;
  readonly revision: number;
}) {
  const [selected, onSelect] = useState<SandboxTab>('overview');
  return (
    <CmaClientProvider client={client} profiles={referenceClient()}>
      <SandboxSections
        onWorkspaceCreated={vi.fn()}
        client={client}
        sandbox={{ ...sandboxFixture(), revision }}
        owner="owner"
        observedAt="2026-11-24T00:00:00Z"
        permissions={{
          createWorkspace: false,
          createAgent: false,
          pauseSandbox: false,
          deleteSandbox: false,
          removeWorkspace: false,
          deleteAgent: false,
          stopAgent: false,
          exportHistory: false,
        }}
        busy={false}
        stale={false}
        readEnabled
        selected={selected}
        onSelect={onSelect}
        onAction={vi.fn()}
        onNavigate={vi.fn()}
      />
      <ToastRegion />
    </CmaClientProvider>
  );
}

it('confirms a tool update in Notifications until the Sandbox revision changes', async () => {
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'owner',
    ready: true,
    checked_at: '2026-11-24T00:00:00Z',
    services: [],
  });
  const replace = vi.spyOn(accessRequests, 'replace').mockResolvedValue({
    id: 'access-1',
    agent_id: AGENT_DETAIL.id,
    status: 'succeeded',
    services: ['chrono-llm-public', 'ornn-api'],
    reason: 'Owner revised scope.',
  });
  const client = agentClient({
    readAgent: async () => ({
      ...AGENT_DETAIL,
      reach: ['chrono-llm-public', 'ornn-api', 'storage'],
    }),
  });
  const user = userEvent.setup();
  const { revision } = sandboxFixture();
  const view = render(<Environment client={client} revision={revision} />);
  await user.click(screen.getByRole('tab', { name: 'Tools & Skills' }));
  await user.click(await screen.findByRole('button', { name: 'Remove Chrono Storage' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Save tools' })).toBeEnabled());
  await user.click(screen.getByRole('button', { name: 'Save tools' }));
  const notifications = await screen.findByRole('list', { name: 'Current notifications' });
  expect(await within(notifications).findByText('Tool access updated.')).toBeVisible();
  expect(replace).toHaveBeenCalledOnce();
  view.rerender(<Environment client={client} revision={revision + 1} />);
  await waitFor(() =>
    expect(within(notifications).queryByText('Tool access updated.')).not.toBeInTheDocument(),
  );
});

it.each(['overview', 'tools'])(
  'withdraws tool access opened from %s before another task detail settles',
  async (entry) => {
    const replacement = {
      ...AGENT_DETAIL,
      id: 'agt_2',
      worktree: { ...AGENT_DETAIL.worktree, id: 'wkt_2' },
    };
    const pending = deferred<typeof AGENT_DETAIL>();
    const working = { ...AGENT_DETAIL, status: 'working' } satisfies typeof AGENT_DETAIL;
    const readAgent = vi.fn((id: string) =>
      id === replacement.id ? pending.promise : Promise.resolve(working),
    );
    const readWorkspace = vi.fn(async () => workspaceFixture('working'));
    const client = agentClient({ readAgent, readWorkspace });
    const { revision } = sandboxFixture();
    render(<Environment client={client} revision={revision} />);
    const user = userEvent.setup();
    if (entry === 'tools') await user.click(screen.getByRole('tab', { name: 'Tools & Skills' }));
    const opener = await screen.findByRole('button', { name: 'Add tool' });
    await waitFor(() => expect(opener).toBeEnabled());
    await user.click(opener);
    const dialog = await screen.findByRole('dialog', { name: 'Add tools' });

    const deleted = workspaceFixture('deleted');
    const [row] = workspaceFixture().agents;
    if (!row) throw new Error('Expected one task in the Workspace fixture.');
    readWorkspace.mockResolvedValue({
      ...deleted,
      agents: [
        ...deleted.agents,
        { ...row, id: replacement.id, worktreeId: replacement.worktree.id },
      ],
    });
    await waitFor(
      () =>
        expect(readAgent.mock.calls.map(([id]) => id)).toEqual([AGENT_DETAIL.id, replacement.id]),
      { timeout: 4_000 },
    );
    expect(dialog).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Add tool' })).not.toBeInTheDocument();

    await act(async () => pending.resolve(replacement));
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Add tools' })).not.toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Add tool' })).toBeEnabled();
    });
  },
);
