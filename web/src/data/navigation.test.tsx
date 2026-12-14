import { act, render, renderHook, screen, waitFor } from '@testing-library/react';
import { ApiError, createClient } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { resourceScopeId, useResourceAuthority } from './resourceQuery';
import { resourceRefusals } from './resourceRefusal';
import { testClient } from '../test/client';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import type { CmaWebClient } from '../api/client';
import { useNavigation } from './navigation';
import { QueryClient, QueryClientProvider, focusManager } from '@tanstack/react-query';
import { createReadRuntime } from './readRuntime';
import { readOnce, watchRead } from './readScheduler';
import { sandboxLifecycleRead } from './resourceAccess';
import { SandboxPage } from '../sandbox/SandboxPage';
import { useSandboxInput } from '../agent/sandboxInput';
import { agentClient } from '../test/agent';
import { deferred } from './testing/deferred.test-support';

vi.mock('./resourceQuery', async (original) => ({
  ...(await original<typeof import('./resourceQuery')>()),
  useResourceAuthority: vi.fn(),
}));

afterEach(() => vi.useRealTimers());

beforeEach(() => {
  vi.mocked(useResourceAuthority).mockReturnValue({
    subject: undefined,
    session: undefined,
    epoch: 0,
    enabled: true,
  });
});

it('reports loading, an empty hierarchy, and a permanent denial without retrying', async () => {
  const response = deferred<{ items: [] }>();
  const list = vi
    .fn<CmaWebClient['listSandboxes']>()
    .mockReturnValueOnce(response.promise)
    .mockRejectedValueOnce(new ApiError(403, 'Hierarchy access denied'));
  const readSandbox = vi.fn<CmaWebClient['readSandbox']>();
  const client = testClient({ listSandboxes: list, readSandbox });
  const { result } = renderHook(() => useNavigation(client));
  expect(result.current.status).toBe('loading');
  await act(async () => response.resolve({ items: [] }));
  expect(result.current).toMatchObject({ status: 'ready', items: [] });
  expect(readSandbox).not.toHaveBeenCalled();

  act(() => result.current.refresh());
  await waitFor(() => expect(result.current.status).toBe('error'));
  expect(result.current).not.toHaveProperty('items');
  expect(list).toHaveBeenCalledTimes(2);
});

it('withdraws the former account hierarchy immediately and cancels a late refresh', async () => {
  const former = new AbortController();
  const current = new AbortController();
  vi.mocked(useResourceAuthority).mockReturnValue({
    subject: 'former',
    session: former.signal,
    epoch: 0,
    enabled: true,
  });
  const sandbox = { ...sandboxFixture(), workspaces: [] };
  const oldRefresh = deferred<{ items: (typeof sandbox)[] }>();
  const newRead = deferred<{ items: [] }>();
  const list = vi
    .fn<CmaWebClient['listSandboxes']>()
    .mockResolvedValueOnce({ items: [sandbox] })
    .mockReturnValueOnce(oldRefresh.promise)
    .mockReturnValueOnce(newRead.promise);
  const details = vi.fn<CmaWebClient['readSandbox']>().mockResolvedValue(sandbox);
  const client = testClient({ listSandboxes: list, readSandbox: details });
  const hook = renderHook(() => useNavigation(client));
  await waitFor(() => expect(hook.result.current.status).toBe('ready'));
  act(() => hook.result.current.refresh());
  await waitFor(() => expect(list).toHaveBeenCalledTimes(2));

  act(() => former.abort());
  vi.mocked(useResourceAuthority).mockReturnValue({
    subject: 'current',
    session: current.signal,
    epoch: 1,
    enabled: true,
  });
  hook.rerender();
  expect.soft(hook.result.current.status).toBe('loading');
  expect.soft(list.mock.calls[1]?.[0]?.signal?.aborted).toBe(true);
  await act(async () => oldRefresh.resolve({ items: [sandbox] }));
  expect.soft(details).toHaveBeenCalledTimes(1);
  await act(async () => newRead.resolve({ items: [] }));
  expect(hook.result.current).toMatchObject({ status: 'ready', items: [] });
});

it('aborts a pending hierarchy read on unmount without expanding a late page', async () => {
  const sandbox = sandboxFixture();
  const response = deferred<{ items: (typeof sandbox)[] }>();
  const list = vi.fn<CmaWebClient['listSandboxes']>().mockReturnValue(response.promise);
  const details = vi.fn<CmaWebClient['readSandbox']>();
  const client = testClient({ listSandboxes: list, readSandbox: details });
  const hook = renderHook(() => useNavigation(client));
  await waitFor(() => expect(list).toHaveBeenCalledOnce());
  hook.unmount();
  expect(list.mock.calls[0]?.[0]?.signal?.aborted).toBe(true);
  await act(async () => response.resolve({ items: [sandbox] }));
  expect(details).not.toHaveBeenCalled();
});

it('withdraws a refused Agent and its Worktree until a fresh hierarchy follows restoration', async () => {
  const original = workspaceFixture();
  const [agent] = original.agents;
  const [worktree] = original.worktrees;
  if (!agent || !worktree) throw new Error('Missing hierarchy fixture');
  const sibling = { ...agent, id: 'sibling', worktreeId: 'sibling-worktree' };
  const workspace = {
    ...original,
    agents: [agent, sibling],
    worktrees: [worktree, { ...worktree, id: sibling.worktreeId, agentId: sibling.id }],
  };
  const sandbox = { ...sandboxFixture(), workspaces: [workspace] };
  const older = deferred<typeof workspace>();
  const fresh = deferred<typeof workspace>();
  const readWorkspace = vi
    .fn<CmaWebClient['readWorkspace']>()
    .mockResolvedValueOnce(workspace)
    .mockReturnValueOnce(older.promise)
    .mockReturnValue(fresh.promise);
  const source = createClient();
  const client = testClient({
    resourceViews: source,
    listSandboxes: async () => ({ items: [sandbox] }),
    readSandbox: async () => sandbox,
    readWorkspace,
  });
  const cache = new QueryClient();
  const scope = resourceRefusals(cache, 'standalone', 0, resourceScopeId(source));
  const point = ['agent', agent.id] as const;
  const { result } = renderHook(() => useNavigation(client), {
    wrapper: ({ children }) => <QueryClientProvider client={cache}>{children}</QueryClientProvider>,
  });
  const projected = () =>
    result.current.status === 'ready' ? result.current.items[0]?.workspaces[0] : undefined;
  await waitFor(() => expect(projected()?.agents).toEqual([agent, sibling]));
  act(() => result.current.refreshFromEvent());
  await waitFor(() => expect(readWorkspace).toHaveBeenCalledTimes(2));
  act(() => scope.refuse(point, scope.beginRead(), 404));
  expect(projected()?.agents).toEqual([sibling]);
  expect(projected()?.worktrees.map((row) => row.agentId)).toEqual([sibling.id]);
  const evidence = scope.current(point);
  if (!evidence) throw new Error('Missing refusal');
  act(() => scope.restore(point, evidence, scope.beginRead()));
  await act(async () => older.resolve(workspace));
  await waitFor(() => expect(readWorkspace).toHaveBeenCalledTimes(3));
  expect(projected()?.agents).toEqual([sibling]);
  await act(async () => fresh.resolve(workspace));
  await waitFor(() => expect(projected()?.agents).toEqual([agent, sibling]));
  expect(readWorkspace).toHaveBeenCalledTimes(3);
});

it('shares the selected Sandbox read between navigation, page, and composer', async () => {
  vi.useFakeTimers();
  const sandbox = { ...sandboxFixture(), workspaces: [] };
  const readSandbox = vi.fn(async () => sandbox);
  const client = agentClient({ readSandbox, listSandboxes: async () => ({ items: [sandbox] }) });
  const queryClient = new QueryClient();
  function Workbench({ showPage = true }: { showPage?: boolean }) {
    const composer = useSandboxInput(client, 'agent', sandbox.id);
    const navigation = useNavigation(client, 0, true, undefined, sandbox.id);
    return (
      <>
        <output aria-label="Observation">{String(composer.inputAvailability.allowed)}</output>
        <output aria-label="Navigation">{navigation.status}</output>
        {showPage && (
          <SandboxPage
            client={client}
            sandboxId={sandbox.id}
            revision={0}
            permissions={{
              createWorkspace: false,
              createAgent: false,
              pauseSandbox: true,
              deleteSandbox: true,
              removeWorkspace: false,
              stopAgent: false,
              deleteAgent: false,
              exportHistory: true,
            }}
            busy={false}
            onAction={vi.fn()}
            onNavigate={vi.fn()}
          />
        )}
      </>
    );
  }
  const workbench = (showPage: boolean) => (
    <QueryClientProvider client={queryClient}>
      <Workbench showPage={showPage} />
    </QueryClientProvider>
  );
  const view = render(workbench(true));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(screen.getByRole('heading', { name: sandbox.name })).toBeVisible();
  expect(screen.getByLabelText('Observation')).toHaveTextContent('true');
  expect(screen.getByLabelText('Navigation')).toHaveTextContent('ready');
  expect(readSandbox).toHaveBeenCalledOnce();
  await act(() => vi.advanceTimersByTimeAsync(59_999));
  expect(readSandbox).toHaveBeenCalledOnce();
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(readSandbox).toHaveBeenCalledTimes(2);
  view.rerender(workbench(false));
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(readSandbox).toHaveBeenCalledTimes(3);
  expect(screen.getByLabelText('Observation')).toHaveTextContent('true');
  view.unmount();
  queryClient.clear();
});

it('retains an outstanding Sandbox receipt when another subscriber reads fresh proof', async () => {
  vi.useFakeTimers();
  focusManager.setFocused(true);
  const runtime = createReadRuntime();
  const sandbox = { ...sandboxFixture(), revision: 1 };
  const readSandbox = vi.fn(async () => sandbox);
  const client = agentClient({ readSandbox });
  const scope = { client, sandboxId: sandbox.id, viewer: null, epoch: 0, enabled: true };
  const page = watchRead(
    runtime,
    sandboxLifecycleRead({ ...scope, receiptRevision: () => 2 }),
    vi.fn(),
  );
  try {
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(page.getSnapshot()).toMatchObject({ kind: 'ready', result: { activity: 'pending' } });
    await act(async () => {
      await readOnce(runtime, sandboxLifecycleRead(scope));
    });
    expect(readSandbox).toHaveBeenCalledTimes(2);
    expect(page.getSnapshot()).toMatchObject({ kind: 'ready', result: { activity: 'pending' } });
    readSandbox.mockResolvedValue({ ...sandbox, revision: 2 });
    await act(() => vi.advanceTimersByTimeAsync(5000));
    expect(page.getSnapshot()).toMatchObject({ kind: 'ready', result: { value: { revision: 2 } } });
    const observed = page.getSnapshot();
    expect(observed.kind === 'ready' && observed.result.activity).toBeUndefined();
  } finally {
    page.dispose();
    runtime.queryClient.clear();
    focusManager.setFocused(undefined);
  }
});
