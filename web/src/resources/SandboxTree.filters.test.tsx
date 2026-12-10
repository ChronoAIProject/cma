import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { createClient } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { SandboxTree } from './SandboxTree';

const row = (id: string, status: string) => ({
  access: 'shared',
  id,
  name: `${status} fixture`,
  status,
  created_at: '2026-11-01T00:00:00Z',
  updated_at: '2026-11-01T00:00:00Z',
  last_activity_at: '2026-11-01T00:00:00Z',
  workspace_count: 0,
  worktree_count: 0,
  agent_count: 0,
});

it.each([true, false])(
  'filters only the authorized page and never scans ahead (shared=%s)',
  async (shared) => {
    const requests: URL[] = [];
    let revoked = false;
    const first = row('sbx_a', 'provisioning');
    const second = row('sbx_b', 'pausing');
    const client = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async (input) => {
        const url = new URL(String(input));
        if (url.pathname === '/api/v1/sandboxes') {
          requests.push(url);
          if (revoked)
            return Response.json({ code: 'forbidden', detail: 'Access revoked' }, { status: 403 });
          return Response.json(
            url.searchParams.has('cursor')
              ? { items: [second, row('sbx_z', 'retired')] }
              : { items: [first], next: 'sbx_a' },
          );
        }
        if (url.pathname.startsWith('/api/v1/resource-access/'))
          return Response.json({
            capabilities: ['view_details'],
            revalidate_at: null,
            policy_revision: 1,
          });
        const record = url.pathname.endsWith('sbx_a') ? first : second;
        return Response.json({ ...record, workspaces: [] });
      },
    });
    const onNavigate = vi.fn();
    const props = { client, shared, organization: shared ? undefined : 'research', onNavigate };
    const view = render(<SandboxTree {...props} statusFilter="pausing" />);
    await screen.findByText('No Sandboxes match Pausing on this page.');
    expect(screen.queryByText('No Sandboxes')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Next Sandboxes' })).toBeEnabled();
    expect(requests).toHaveLength(1);
    expect(requests[0]?.searchParams.get('shared')).toBe(shared ? 'true' : null);
    expect(requests[0]?.searchParams.get('organization')).toBe(shared ? null : 'research');
    expect(requests[0]?.searchParams.has('status')).toBe(false);
    view.rerender(<SandboxTree {...props} statusFilter="provisioning" />);
    const group = screen.getByRole('region', { name: 'Provisioning sandboxes' });
    expect(
      await within(group).findByRole('treeitem', { name: /provisioning fixture/ }),
    ).toBeVisible();
    expect(group.querySelector('.resource-tree__count')).toHaveTextContent('1');
    expect(requests).toHaveLength(1);
    await userEvent.setup().click(screen.getByRole('button', { name: 'Next Sandboxes' }));
    await screen.findByText('No Sandboxes match Provisioning on this page.');
    expect(requests).toHaveLength(2);
    expect(requests[1]?.searchParams.get('cursor')).toBe('sbx_a');
    view.rerender(<SandboxTree {...props} statusFilter="pausing" />);
    expect(await screen.findByRole('treeitem', { name: /pausing fixture/ })).toBeVisible();
    expect(requests).toHaveLength(2);
    expect(screen.queryByText('retired fixture')).not.toBeInTheDocument();
    revoked = true;
    await userEvent.setup().click(
      screen.getByRole('button', {
        name: shared ? 'Refresh shared Sandboxes' : 'Refresh organization',
      }),
    );
    expect(await screen.findByRole('alert')).toBeVisible();
    expect(screen.queryByRole('treeitem')).not.toBeInTheDocument();
    expect(onNavigate).not.toHaveBeenCalled();
  },
);

it('names the selected status when the authorized page itself is empty', async () => {
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async () => Response.json({ items: [] }),
  });
  render(<SandboxTree client={client} shared statusFilter="provisioning" onNavigate={vi.fn()} />);
  expect(await screen.findByText('No Sandboxes match Provisioning on this page.')).toBeVisible();
});

it.each([true, false])(
  'shows Sandbox runtime updates on authorized child rows through completion (shared=%s)',
  async (shared) => {
    const sandbox = {
      ...row('sbx_update', 'rotating'),
      name: 'Review Sandbox',
      workspace_count: 1,
      worktree_count: 2,
      agent_count: 2,
    };
    const workspace = {
      access: 'shared',
      id: 'wsp_review',
      sandbox_id: sandbox.id,
      name: 'Review Workspace',
      status: 'ready',
      created_at: sandbox.created_at,
      worktree_count: 2,
      agent_count: 2,
    };
    const parent = { sandbox_id: sandbox.id, workspace_id: workspace.id };
    const agents = ['ready', 'stopped'].map((status) => ({
      ...parent,
      id: `agt_${status}`,
      worktree_id: `wkt_${status}`,
      title: `${status} conversation`,
      status,
      updated_at: sandbox.updated_at,
    }));
    const worktrees = agents.map((agent) => ({
      ...parent,
      access: 'shared',
      id: agent.worktree_id,
      name: agent.title,
      status: 'ready',
      agent_id: agent.id,
    }));
    const client = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async (input) => {
        const { pathname } = new URL(String(input));
        if (pathname === '/api/v1/sandboxes') return Response.json({ items: [sandbox] });
        if (pathname.startsWith('/api/v1/resource-access/'))
          return Response.json({
            capabilities: ['view_details'],
            revalidate_at: null,
            policy_revision: 1,
          });
        if (pathname === `/api/v1/sandboxes/${sandbox.id}`)
          return Response.json({ ...sandbox, workspaces: [workspace] });
        if (pathname === `/api/v1/workspaces/${workspace.id}`)
          return Response.json({ ...workspace, worktrees, agents });
        expect(pathname).toMatch(/^\/api\/v1\/agents\/agt_(ready|stopped)\/channel-usage$/);
        return new Response(null, { status: 404 });
      },
    });
    const props = {
      client,
      shared,
      organization: shared ? undefined : 'research',
      onNavigate: vi.fn(),
    };
    const view = render(<SandboxTree {...props} statusFilter="rotating" />);
    const rowStatus = async (name: string) =>
      (await screen.findByRole('treeitem', { name: new RegExp(name) })).querySelector(
        '.tree-row__state',
      );
    await userEvent.click(await screen.findByRole('button', { name: `Expand ${sandbox.name}` }));
    expect(await rowStatus(sandbox.name)).toHaveTextContent('Updating environment');
    expect(await rowStatus('ready conversation')).toHaveTextContent('Updating runtime');
    expect(await rowStatus('stopped conversation')).toHaveTextContent('Stopped');

    sandbox.status = 'active';
    await userEvent.setup().click(
      screen.getByRole('button', {
        name: shared ? 'Refresh shared Sandboxes' : 'Refresh organization',
      }),
    );
    await screen.findByText('No Sandboxes match Updating runtime on this page.');
    view.rerender(<SandboxTree {...props} statusFilter="active" />);
    expect(
      screen.queryByRole('treeitem', { name: new RegExp(workspace.name) }),
    ).not.toBeInTheDocument();
    expect(await rowStatus('ready conversation')).toHaveTextContent('Ready');
    expect(await rowStatus('stopped conversation')).toHaveTextContent('Stopped');
  },
);

it.each([true, false])(
  'agrees with the row label and respects the lifecycle fields exposed to the scope (shared=%s)',
  async (shared) => {
    const wire = (id: string, name: string, status: string) => ({
      ...row(id, status),
      name,
      access: shared ? 'shared' : undefined,
      profile: { id: 'sbp_fixture', revision: 1 },
      limits: { max_workspaces: 1, max_agents_per_workspace: 1 },
      revision: 2,
    });
    const operation = {
      op_id: 'fixture-operation',
      op_kind: 'update_sandbox_image',
      phase: 'executing',
    };
    const updating = {
      ...wire('sbx_a', 'Update with operation', 'active'),
      lifecycle: { pause: { allowed: false }, revive: { allowed: false }, operation },
    };
    const records = [
      updating,
      wire('sbx_b', 'Update with status', 'rotating'),
      wire('sbx_c', 'Paused parent', 'paused'),
      wire('sbx_d', 'Settled', 'active'),
    ];
    const client = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async (input) => {
        const { pathname } = new URL(String(input));
        if (pathname === '/api/v1/sandboxes') return Response.json({ items: records });
        if (pathname.startsWith('/api/v1/resource-access/'))
          return Response.json({ capabilities: ['view_details'], policy_revision: 1 });
        const entry = records.find((record) => pathname.endsWith(record.id));
        return Response.json({ ...entry, workspaces: [] });
      },
    });
    const props = {
      client,
      shared,
      organization: shared ? undefined : 'research',
      onNavigate: vi.fn(),
    };
    const view = render(<SandboxTree {...props} />);
    const live = await screen.findByRole('tree', { name: 'Active sandboxes' });
    await waitFor(() => expect(live).not.toHaveAttribute('aria-busy'));
    const liveNames = within(live)
      .getAllByRole('treeitem')
      .filter((item) => item.querySelector('.tree-row__state')?.textContent === 'Running')
      .map((item) => item.textContent);
    expect(liveNames).toHaveLength(shared ? 2 : 1);
    view.rerender(<SandboxTree {...props} statusFilter="active" />);
    expect(screen.getAllByRole('treeitem').map((item) => item.textContent)).toEqual(liveNames);
    view.rerender(<SandboxTree {...props} statusFilter="rotating" />);
    const group = screen.getByRole('region', { name: 'Updating runtime sandboxes' });
    const candidates = within(group).getAllByRole('treeitem');
    expect(candidates).toHaveLength(shared ? 1 : 2);
    expect(group.querySelector('.resource-tree__count')).toHaveTextContent(shared ? '1' : '2');
    for (const item of candidates) expect(item).toHaveTextContent('Updating environment');
    expect(group).not.toHaveTextContent('Paused parent');
    view.rerender(<SandboxTree {...props} statusFilter="paused" />);
    expect(screen.getByRole('treeitem')).toHaveTextContent('Paused');
  },
);

it('keeps sandbox access pending until enrichment settles and shows unavailable only after failure', async () => {
  const ok = { ...row('sbx_a_ok', 'active'), name: 'Authorized Sandbox' };
  const denied = { ...row('sbx_b_denied', 'active'), name: 'Revoked Sandbox' };
  const pending = new Map<string, (response: Response) => void>();
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const { pathname } = new URL(String(input));
      if (pathname === '/api/v1/sandboxes') return Response.json({ items: [ok, denied] });
      if (pathname.startsWith('/api/v1/resource-access/sandbox/')) {
        const id = pathname.split('/').at(-1)!;
        return new Promise<Response>((resolve) => {
          pending.set(id, resolve);
        });
      }
      if (pathname === '/api/v1/organizations')
        return Response.json({
          items: [{ id: 'org_1', display_name: 'Research', role: 'viewer' }],
        });
      const record = pathname.endsWith('sbx_a_ok') ? ok : denied;
      return Response.json({ ...record, workspaces: [] });
    },
  });
  render(<SandboxTree client={client} shared onNavigate={vi.fn()} />);
  const tree = await screen.findByRole('tree', { name: 'Active sandboxes' });
  await waitFor(() => expect(pending.size).toBe(2));

  expect(tree).toHaveAttribute('aria-busy', 'true');
  expect(within(tree).getAllByText('Checking access…')).toHaveLength(2);
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();

  await act(async () => {
    pending.get('sbx_a_ok')?.(
      Response.json({
        owner: { kind: 'organization', organization_id: 'org_1' },
        capabilities: ['view_details'],
        revalidate_at: null,
        policy_revision: 1,
      }),
    );
    pending.get('sbx_b_denied')?.(
      Response.json({ code: 'forbidden', detail: 'Access removed' }, { status: 403 }),
    );
  });

  await waitFor(() =>
    expect(within(tree).getByText('Owner: Research · Your access: View only')).toBeInTheDocument(),
  );
  expect(
    within(tree).getByText('Owner: Unavailable · Your access: Unavailable'),
  ).toBeInTheDocument();
  expect(tree).not.toHaveAttribute('aria-busy');
});
