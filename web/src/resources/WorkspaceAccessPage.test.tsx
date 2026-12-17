import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { createClient } from '@cma/client';
import { expect, it, vi } from 'vitest';
import type { TreePermissions } from '../shell/Tree';
import { agentClient } from '../test/agent';
import { workspaceFixture } from '../test/hierarchy';
import { WIRE_WORKSPACE_DETAIL } from '../test/rest';
import { WorkspaceAccessPage } from './WorkspaceAccessPage';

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

/** The accessible-read client; `shared` decides how the Workspace is classified. */
function resourceViews(shared: boolean, refused = false) {
  const fetch = vi.fn(async (input: RequestInfo | URL) => {
    const path = new URL(String(input)).pathname;
    if (refused)
      return Response.json({ code: 'resource_not_found', detail: 'No access.' }, { status: 404 });
    if (path.includes('/resource-access/'))
      return Response.json({
        capabilities: ['view_details'],
        revalidate_at: null,
        policy_revision: 1,
      });
    if (path.endsWith('/workspaces/wsp_1'))
      return Response.json({
        ...WIRE_WORKSPACE_DETAIL,
        id: 'wsp_1',
        ...(shared
          ? {
              access: 'shared',
              name: 'Shared workspace',
              worktrees: [],
              agents: [],
              worktree_count: 0,
              agent_count: 0,
            }
          : {
              worktrees: WIRE_WORKSPACE_DETAIL.worktrees.map((row) => ({
                ...row,
                workspace_id: 'wsp_1',
              })),
              agents: WIRE_WORKSPACE_DETAIL.agents.map((row) => ({
                ...row,
                workspace_id: 'wsp_1',
              })),
            }),
      });
    throw new Error(`Unexpected resource request ${path}`);
  });
  return createClient({ baseUrl: 'https://fixture.invalid', fetch });
}

function show(views?: ReturnType<typeof resourceViews>) {
  const readWorkspace = vi.fn(async () => workspaceFixture());
  render(
    <WorkspaceAccessPage
      client={agentClient({ resourceViews: views, readWorkspace })}
      id="wsp_1"
      revision={0}
      permissions={permissions}
      busy={false}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );
  return readWorkspace;
}

it('gives the owner their own Workspace page', async () => {
  const readWorkspace = show(resourceViews(false));
  expect(
    await screen.findByRole('button', { name: 'New agent in this Workspace' }),
  ).toBeInTheDocument();
  expect(screen.getByRole('heading', { name: 'Agents and Worktrees' })).toBeInTheDocument();
  expect(
    screen.queryByRole('button', { name: 'Refresh Workspace access' }),
  ).not.toBeInTheDocument();
  expect(readWorkspace).toHaveBeenCalled();
});

it('keeps the shared projection, without owner actions or owner reads, for a shared reader', async () => {
  const readWorkspace = show(resourceViews(true));
  expect(await screen.findByRole('heading', { name: 'Shared workspace' })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Refresh Workspace access' })).toBeInTheDocument();
  expect(
    screen.queryByRole('button', { name: 'New agent in this Workspace' }),
  ).not.toBeInTheDocument();
  expect(readWorkspace).not.toHaveBeenCalled();
});

it('lets the owner reads decide without an accessible-read client', async () => {
  show(undefined);
  expect(
    await screen.findByRole('button', { name: 'New agent in this Workspace' }),
  ).toBeInTheDocument();
});

it('shows neither page when the access check is refused', async () => {
  const readWorkspace = show(resourceViews(false, true));
  expect(await screen.findByRole('button', { name: 'Check Workspace access' })).toBeInTheDocument();
  expect(
    screen.queryByRole('button', { name: 'New agent in this Workspace' }),
  ).not.toBeInTheDocument();
  expect(readWorkspace).not.toHaveBeenCalled();
});

it.each([undefined, '3'])(
  'rechecks protected Workspace reads from Retry independently of polling (Retry-After: %s)',
  async (retryAfter) => {
    vi.useFakeTimers();
    const random = vi.spyOn(Math, 'random').mockReturnValue(0);
    try {
      const reads: string[] = [];
      let unavailable = true;
      const client = createClient({
        baseUrl: 'https://fixture.invalid',
        fetch: async (input, init) => {
          expect(init?.method ?? 'GET').toBe('GET');
          const path = new URL(String(input)).pathname;
          reads.push(path);
          if (path === '/api/v1/resource-access/workspace/wsp_1')
            return Response.json({
              capabilities: ['view_details'],
              owner: { kind: 'person', is_current_person: true },
              revalidate_at: null,
              policy_revision: 1,
            });
          expect(path).toBe('/api/v1/workspaces/wsp_1');
          if (unavailable)
            return Response.json(
              {
                status: 503,
                title: 'Identity service temporarily unavailable',
                code: 'identity_unavailable',
                retryable: true,
              },
              { status: 503, headers: retryAfter ? { 'Retry-After': retryAfter } : {} },
            );
          return Response.json({
            ...WIRE_WORKSPACE_DETAIL,
            id: 'wsp_1',
            worktrees: [],
            worktree_count: 0,
            agents: [],
            agent_count: 0,
          });
        },
      });
      const readWorkspace = show(client);
      await act(async () => {});
      expect(screen.getByRole('heading', { name: 'Workspace unavailable' })).toBeVisible();
      const retry = screen.getByRole('button', { name: 'Check Workspace access' });
      const before = reads.length;
      expect(before).toBe(2);
      expect(readWorkspace).not.toHaveBeenCalled();
      unavailable = false;
      if (retryAfter) {
        expect(retry).toHaveAttribute('aria-disabled', 'true');
        await act(async () => {
          fireEvent.click(retry);
          fireEvent.click(retry);
          fireEvent.focus(window);
          fireEvent(window, new Event('online'));
        });
        await act(() => vi.advanceTimersByTimeAsync(2999));
        expect(reads).toHaveLength(before);
        await act(() => vi.advanceTimersByTimeAsync(1));
      }
      expect(retry).not.toHaveAttribute('aria-disabled', 'true');
      expect(reads).toHaveLength(before);
      await act(async () => fireEvent.click(retry));
      expect(reads.slice(before, before + 3)).toEqual([
        '/api/v1/resource-access/workspace/wsp_1',
        '/api/v1/workspaces/wsp_1',
        '/api/v1/resource-access/workspace/wsp_1',
      ]);
      expect(readWorkspace).toHaveBeenCalledOnce();
      expect(screen.getByRole('heading', { name: 'Agents and Worktrees' })).toBeVisible();
    } finally {
      random.mockRestore();
      vi.useRealTimers();
    }
  },
);

it('keeps shared Workspace Agent access pending until enrichment resolves', async () => {
  const pending: ((response: Response) => void)[] = [];
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const path = new URL(String(input)).pathname;
      if (path === '/api/v1/resource-access/workspace/wsp_1')
        return Response.json({
          owner: { kind: 'person', is_current_person: false },
          capabilities: ['view_details'],
          revalidate_at: null,
          policy_revision: 1,
        });
      if (path === '/api/v1/resource-access/agent/agt_shared_1')
        return new Promise<Response>((resolve) => {
          pending.push(resolve);
        });
      if (path === '/api/v1/workspaces/wsp_1')
        return Response.json({
          access: 'shared',
          id: 'wsp_1',
          sandbox_id: 'sbx_1',
          name: 'Shared workspace',
          status: 'ready',
          created_at: '2026-09-01T00:00:00Z',
          worktrees: [
            {
              access: 'shared',
              id: 'wt_shared_1',
              sandbox_id: 'sbx_1',
              workspace_id: 'wsp_1',
              name: 'Review branch',
              status: 'ready',
              agent_id: 'agt_shared_1',
            },
          ],
          worktree_count: 1,
          agent_count: 1,
          agents: [
            {
              id: 'agt_shared_1',
              sandbox_id: 'sbx_1',
              workspace_id: 'wsp_1',
              worktree_id: 'wt_shared_1',
              status: 'ready',
              title: 'Shared Workspace Agent',
              updated_at: '2026-09-01T00:00:00Z',
            },
          ],
        });
      return Response.json({ code: 'not_found' }, { status: 404 });
    },
  });
  show(client);
  await screen.findByRole('link', { name: 'Shared Workspace Agent' });
  await waitFor(() => expect(pending).toHaveLength(1));
  expect(screen.getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();
  await act(async () =>
    pending.splice(0).forEach((resolve) =>
      resolve(
        Response.json({
          owner: { kind: 'person', is_current_person: false },
          capabilities: ['view_details', 'interact'],
          revalidate_at: null,
          policy_revision: 1,
        }),
      ),
    ),
  );
  expect(
    await screen.findByText('Owner: Personal owner · Your access: Can interact'),
  ).toBeInTheDocument();
  expect(screen.queryByText('Checking access…')).not.toBeInTheDocument();
});
