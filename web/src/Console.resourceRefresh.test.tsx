import { ApiError, createClient } from '@cma/client';
import { connectionClient } from './connections/client';
import { useEffect, useState } from 'react';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from './api/context';
import { Console } from './Console';
import { ToastRegion } from './ui/ToastRegion';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, AGENT_USAGE, agentClient } from './test/agent';
import { sandboxFixture, workspaceFixture } from './test/hierarchy';
import type { AgentEvent, ResourcePage, SandboxStatus } from './api/types';
import { AuthContextProvider } from './auth/context';
import type { AuthProvider, User } from './auth/types';
import { QueryIdentityProvider } from './data/QueryIdentityProvider';
import { deferred } from './data/testing/deferred.test-support';
import type { AppRoute } from './routing/routes';
import { WIRE_AGENT } from './test/rest';

const desktop = vi.hoisted(() => ({ mount: vi.fn(), unmount: vi.fn() }));
vi.mock('./agent/DesktopPanel', () => ({
  DesktopPanel: ({ runtimeReady }: { runtimeReady: boolean }) => {
    useEffect(() => {
      desktop.mount();
      return desktop.unmount;
    }, []);
    return <div data-testid="desktop">{runtimeReady ? 'Desktop ready' : 'Desktop waiting'}</div>;
  },
}));

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

it.each([false, true])(
  'retains the current desktop and history through unrelated Sandbox acceptance/completion (pending history: %s)',
  async (pendingHistory) => {
    vi.useFakeTimers();
    const originalMedia = window.matchMedia;
    vi.spyOn(window, 'matchMedia').mockImplementation((query) => ({
      ...originalMedia(query),
      matches: query.includes('min-width'),
    }));
    let status: SandboxStatus = 'active';
    const other = () => ({
      ...sandboxFixture(status),
      id: 'sbx_2',
      name: 'Borealis',
      workspaces: [],
    });
    let finish!: (value: ResourcePage<AgentEvent, number>) => void;
    const page = new Promise<ResourcePage<AgentEvent, number>>((resolve) => {
      finish = resolve;
    });
    const readAgentEvents = vi.fn().mockResolvedValue({ items: [] });
    if (pendingHistory)
      readAgentEvents.mockResolvedValueOnce({ items: [], next: 4 }).mockReturnValueOnce(page);
    const readAgent = vi.fn(async () => ({ ...AGENT_DETAIL, desktop: true }));
    const readAgentTranscript = vi.fn(async () => AGENT_TRANSCRIPT);
    const readAgentUsage = vi.fn(async () => AGENT_USAGE);
    const pauseSandbox = vi.fn(async () => {
      status = 'pausing';
      return other().revision;
    });
    const client = agentClient({
      listSandboxes: async () => ({ items: [sandboxFixture(), other()] }),
      readSandbox: async (id) => (id === 'sbx_2' ? other() : sandboxFixture()),
      readAgent,
      readAgentTranscript,
      readAgentUsage,
      readAgentEvents,
      pauseSandbox,
    });
    const replay = vi.spyOn(client, 'replayAgent');
    const view = render(
      <CmaClientProvider client={client}>
        <Console
          user={{
            id: 'owner',
            handle: 'Owner',
            visitor: false,
            capabilities: ['use_own_sandboxes'],
          }}
          route={{ kind: 'agent', agentId: 'agt_1' }}
          onNavigate={vi.fn()}
          onSignOut={vi.fn()}
        />
        <ToastRegion />
      </CmaClientProvider>,
    );
    await act(async () => {
      await vi.dynamicImportSettled();
      await vi.advanceTimersByTimeAsync(0);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Show Agent computer' }));
    const panel = screen.getByTestId('desktop');
    expect(panel).toHaveTextContent('Desktop ready');
    const message = screen.getByRole('textbox', { name: 'Message' });
    fireEvent.change(message, { target: { value: 'Retain this draft' } });
    const messages = [...document.querySelectorAll('article.message')];
    const signals = readAgentEvents.mock.calls.map((call) => call[1]?.signal as AbortSignal);
    const initialEvents = readAgentEvents.mock.calls.length;
    const initialReplay = replay.mock.calls.length;
    fireEvent.click(screen.getByRole('button', { name: 'Environments' }));
    fireEvent.click(screen.getByRole('button', { name: 'Expand Idle · No tasks sandboxes' }));
    fireEvent.click(screen.getByRole('button', { name: 'Options for Borealis' }));
    await act(async () => fireEvent.click(screen.getByRole('menuitem', { name: 'Pause' })));
    expect(pauseSandbox).toHaveBeenCalledOnce();
    expect(
      within(screen.getByRole('list', { name: 'Current notifications' })).getByText(
        'Pause request accepted.',
      ),
    ).toBeVisible();
    status = 'paused';
    await act(() => vi.advanceTimersByTimeAsync(2000));
    expect(
      within(screen.getByRole('list', { name: 'Current notifications' })).getByText(
        'Sandbox paused.',
      ),
    ).toBeVisible();
    expect(readAgent).toHaveBeenCalledOnce();
    expect(readAgentTranscript).toHaveBeenCalledOnce();
    expect(readAgentUsage).toHaveBeenCalledOnce();
    expect(readAgentEvents).toHaveBeenCalledTimes(initialEvents);
    expect(replay).toHaveBeenCalledTimes(initialReplay);
    expect(signals.every((signal) => !signal.aborted)).toBe(true);
    expect(screen.getByTestId('desktop')).toBe(panel);
    expect(desktop.mount).toHaveBeenCalledOnce();
    expect(desktop.unmount).not.toHaveBeenCalled();
    expect(screen.getByRole('textbox', { name: 'Message' })).toBe(message);
    expect(message).toHaveValue('Retain this draft');
    expect([...document.querySelectorAll('article.message')]).toEqual(messages);
    if (pendingHistory) await act(async () => finish({ items: [] }));
    view.unmount();
  },
);

it('keeps the desktop mounted while its own Sandbox pauses and resumes, including pending history', async () => {
  vi.useFakeTimers();
  const originalMedia = window.matchMedia;
  vi.spyOn(window, 'matchMedia').mockImplementation((query) => ({
    ...originalMedia(query),
    matches: query.includes('min-width'),
  }));
  let status: SandboxStatus = 'active';
  let finish!: (value: ResourcePage<AgentEvent, number>) => void;
  const remaining = new Promise<ResourcePage<AgentEvent, number>>((resolve) => {
    finish = resolve;
  });
  const readAgentEvents = vi
    .fn()
    .mockResolvedValueOnce({ items: [], next: 4 })
    .mockReturnValueOnce(remaining);
  const readAgent = vi.fn(async () => ({
    ...AGENT_DETAIL,
    desktop: true,
    sandbox: { ...AGENT_DETAIL.sandbox, status },
  }));
  const readAgentTranscript = vi.fn(async () => AGENT_TRANSCRIPT);
  const client = agentClient({
    listSandboxes: async () => ({ items: [sandboxFixture(status)] }),
    readSandbox: async () => sandboxFixture(status),
    readAgent,
    readAgentEvents,
    readAgentTranscript,
    pauseSandbox: async () => {
      status = 'pausing';
      return sandboxFixture(status).revision;
    },
    reviveSandbox: async () => {
      status = 'reviving';
      return sandboxFixture(status).revision;
    },
  });
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'owner',
    ready: true,
    checked_at: AGENT_DETAIL.updatedAt,
    services: [],
  });
  const view = render(
    <CmaClientProvider client={client}>
      <Console
        user={{ id: 'owner', handle: 'Owner', visitor: false, capabilities: ['use_own_sandboxes'] }}
        route={{ kind: 'agent', agentId: 'agt_1' }}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
      <ToastRegion />
    </CmaClientProvider>,
  );
  await act(async () => {
    await vi.dynamicImportSettled();
    await vi.advanceTimersByTimeAsync(0);
  });
  fireEvent.click(screen.getByRole('button', { name: 'Show Agent computer' }));
  const panel = screen.getByTestId('desktop');
  const message = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(message, { target: { value: 'Keep my draft' } });
  fireEvent.click(screen.getByRole('button', { name: 'Environments' }));
  fireEvent.click(screen.getByRole('button', { name: 'Options for Atlas' }));
  await act(async () => fireEvent.click(screen.getByRole('menuitem', { name: 'Pause' })));
  expect(readAgent).toHaveBeenCalledTimes(2);
  expect(panel).toHaveTextContent('Desktop waiting');
  status = 'paused';
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(readAgent).toHaveBeenCalledTimes(3);
  expect(
    within(screen.getByRole('list', { name: 'Current notifications' })).getByText(
      'Sandbox paused.',
    ),
  ).toBeVisible();
  // Finishing the old history request must not restore its opening Active metadata.
  await act(async () => finish({ items: [] }));
  expect(panel).toHaveTextContent('Desktop waiting');
  fireEvent.click(screen.getByRole('button', { name: 'Expand Paused sandboxes' }));
  fireEvent.click(screen.getByRole('button', { name: 'Options for Atlas' }));
  await act(async () => fireEvent.click(screen.getByRole('menuitem', { name: 'Resume' })));
  expect(readAgent).toHaveBeenCalledTimes(4);
  status = 'active';
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(readAgent).toHaveBeenCalledTimes(5);
  expect(panel).toHaveTextContent('Desktop ready');
  expect(screen.getByTestId('desktop')).toBe(panel);
  expect(desktop.mount).toHaveBeenCalledOnce();
  expect(desktop.unmount).not.toHaveBeenCalled();
  expect(readAgentTranscript).toHaveBeenCalledOnce();
  expect(readAgentEvents.mock.calls.map((call) => call[1].cursor)).toEqual([0, 4]);
  expect(readAgentEvents.mock.calls[1]![1].signal.aborted).toBe(false);
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(message);
  expect(message).toHaveValue('Keep my draft');
  view.unmount();
});

it('leaves the existing unavailable state after deleting the current Workspace', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => undefined);
  let removed = false;
  const removeWorkspace = vi.fn(async () => {
    removed = true;
  });
  const readAgent = vi.fn(async () => {
    if (removed) throw new ApiError(404, 'Agent was deleted with its Workspace');
    return { ...AGENT_DETAIL, status: 'stopped' as const };
  });
  const otherWorkspace = {
    ...workspaceFixture(),
    id: 'wsp_other',
    name: 'Other directory',
    path: '/workspaces/other-directory',
    agents: [],
    worktrees: [],
    agentCount: 0,
    worktreeCount: 0,
  };
  const readWorkspace = vi.fn(async (id: string) =>
    id === otherWorkspace.id
      ? otherWorkspace
      : {
          ...workspaceFixture('stopped'),
          status: removed ? ('removed' as const) : ('ready' as const),
        },
  );
  const sandbox = {
    ...sandboxFixture(),
    workspaceCount: 2,
    workspaces: [workspaceFixture('stopped'), otherWorkspace],
  };
  const client = agentClient({
    listSandboxes: async () => ({ items: [sandbox] }),
    readSandbox: async () => sandbox,
    readAgent,
    readWorkspace,
    removeWorkspace,
  });
  const view = render(
    <CmaClientProvider client={client}>
      <Console
        user={{ id: 'owner', handle: 'Owner', visitor: false, capabilities: ['use_own_sandboxes'] }}
        route={{ kind: 'agent', agentId: 'agt_1' }}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
    </CmaClientProvider>,
  );
  await screen.findByRole('heading', { name: AGENT_DETAIL.title });
  fireEvent.click(screen.getByRole('button', { name: 'Environments' }));
  fireEvent.click(screen.getByRole('button', { name: 'Expand Atlas' }));
  fireEvent.click(screen.getByRole('button', { name: /Options for.*chrono-bot/ }));
  await act(async () => fireEvent.click(screen.getByRole('menuitem', { name: 'Remove' })));
  fireEvent.click(screen.getByRole('checkbox'));
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Delete Workspace' })));
  expect(removeWorkspace).toHaveBeenCalledOnce();
  expect(await screen.findByRole('heading', { name: 'Agent unavailable' })).toBeVisible();
  expect(screen.getByRole('alert')).toHaveTextContent('This Agent is no longer available.');
  expect(screen.getByRole('button', { name: 'Back to Agents' })).toBeVisible();
  view.unmount();
});

it('keeps the reopened Agent title when the personal hierarchy settles after an Inventory re-grant', async () => {
  const { id, updatedAt } = AGENT_DETAIL;
  const fresh = { ...AGENT_DETAIL, title: 'Restored Agent title' };
  const available = { id: 'agt_available', title: 'Another available task' };
  const staleTitle = 'Previous hierarchy title';
  const originalWorkspace = workspaceFixture();
  const workspace = {
    ...originalWorkspace,
    agents: originalWorkspace.agents.map((agent) => ({ ...agent, title: staleTitle })),
  };
  const heldHierarchy = deferred<typeof workspace>();
  let granted = false;
  let holdNextHierarchy = false;
  const resourceViews = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const path = new URL(String(input)).pathname;
      if (path.endsWith('/agents/provenance'))
        return Response.json({
          items: [
            {
              agent_id: id,
              title: fresh.title,
              status: 'ready',
              creation_origin: 'manual',
              created_at: AGENT_DETAIL.createdAt,
              updated_at: updatedAt,
            },
            {
              agent_id: available.id,
              title: available.title,
              status: 'ready',
              creation_origin: 'manual',
              created_at: AGENT_DETAIL.createdAt,
              updated_at: updatedAt,
            },
          ],
        });
      if (path.endsWith('/organizations')) return Response.json({ items: [] });
      if (
        path.endsWith(`/resource-access/agent/${id}`) ||
        path.endsWith(`/resource-access/agent/${available.id}`)
      )
        return Response.json({
          capabilities: ['view_details', 'view_history'],
          owner: { kind: 'person', is_current_person: true },
          revalidate_at: null,
          policy_revision: 1,
        });
      if (path.endsWith(`/agents/${id}`))
        return granted
          ? Response.json({
              ...WIRE_AGENT,
              id,
              title: fresh.title,
              updated_at: updatedAt,
              workspace: { ...WIRE_AGENT.workspace, id: workspace.id },
              worktree: { ...WIRE_AGENT.worktree, id: AGENT_DETAIL.worktree.id },
              sandbox: { ...WIRE_AGENT.sandbox, id: workspace.sandboxId },
            })
          : Response.json({ code: 'resource_not_found', detail: id }, { status: 404 });
      if (path.endsWith(`/agents/${available.id}`))
        return Response.json({ ...WIRE_AGENT, ...available });
      throw new Error('Unexpected fixture endpoint.');
    },
  });
  const readWorkspace = vi.fn(async () => {
    if (!holdNextHierarchy) return workspace;
    holdNextHierarchy = false;
    return heldHierarchy.promise;
  });
  const client = agentClient({ resourceViews, readWorkspace, readAgent: async () => fresh });
  const user: User = {
    id: 'owner',
    handle: 'Owner',
    visitor: false,
    capabilities: ['use_own_sandboxes'],
  };
  const provider: AuthProvider = {
    current: async () => ({ status: 'authenticated', user }),
    signIn: vi.fn(),
    signOut: vi.fn(),
  };
  function RoutedConsole() {
    const [route, setRoute] = useState<AppRoute>({ kind: 'inventory' });
    return <Console user={user} route={route} onNavigate={setRoute} onSignOut={vi.fn()} />;
  }
  render(
    <AuthContextProvider provider={provider}>
      <QueryIdentityProvider epoch={0}>
        <CmaClientProvider client={client}>
          <RoutedConsole />
        </CmaClientProvider>
      </QueryIdentityProvider>
    </AuthContextProvider>,
  );
  const main = within(screen.getByRole('main'));
  fireEvent.click(await main.findByRole('link', { name: fresh.title }));
  await main.findByRole('heading', { name: 'Task unavailable in this account' });
  fireEvent.click(main.getByRole('link', { name: 'Go to Personal' }));
  await main.findByRole('link', { name: available.title });
  expect(document.body).not.toHaveTextContent(fresh.title);
  expect(document.body).not.toHaveTextContent(staleTitle);

  const previousReads = readWorkspace.mock.calls.length;
  granted = true;
  holdNextHierarchy = true;
  fireEvent.click(main.getByRole('button', { name: 'Refresh' }));
  const row = await main.findByRole('link', { name: fresh.title });
  await waitFor(() => expect(readWorkspace.mock.calls.length).toBe(previousReads + 1));
  fireEvent.click(row);
  await main.findByRole('heading', { name: fresh.title });
  await act(async () => heldHierarchy.resolve(workspace));
  expect(main.getByRole('heading', { name: fresh.title })).toBeVisible();
});
