import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { createClient } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { deferred } from '../data/testing/deferred.test-support';
import { SharedAgentNavigation } from './SharedAgentNavigation';

const task = {
  agent_id: 'agt_shared_task',
  title: 'Shared research',
  status: 'ready',
  task_status: 'completed',
  created_at: '2026-11-03T00:00:00Z',
  updated_at: '2026-11-03T00:00:00Z',
  creation_origin: 'manual',
};

it.each([
  { shared: true, status: 'all', empty: 'No shared tasks' },
  { shared: false, status: 'all', empty: 'No tasks' },
  { shared: true, status: 'failed', empty: 'No matching tasks' },
])(
  'keeps the empty $empty state quiet and hides unused pagination',
  async ({ shared, status, empty }) => {
    const client = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async () => Response.json({ items: [] }),
    });
    const actor = userEvent.setup();
    render(
      <SharedAgentNavigation
        client={client}
        shared={shared}
        organization={shared ? undefined : 'research'}
        statusFilter={status}
        onNavigate={vi.fn()}
      />,
    );
    expect(await screen.findByText(empty)).toBeVisible();
    const inventory = screen.getByRole('link', { name: /^View all/ });
    expect(inventory).toHaveTextContent('View all');
    expect(screen.getByRole('button', { name: 'Refresh Agents' }).textContent).toBe('');
    expect(screen.queryByRole('group', { name: 'Task pages' })).not.toBeInTheDocument();
    await actor.hover(screen.getByRole('button', { name: 'Refresh Agents' }));
    expect(await screen.findByRole('tooltip')).toHaveTextContent('Refresh tasks');
  },
);

it.each([false, true])('ignores Refresh while a page is loading (paging=%s)', async (paging) => {
  const holdPage = deferred<void>();
  const cursors: (string | null)[] = [];
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const cursor = new URL(String(input)).searchParams.get('cursor');
      cursors.push(cursor);
      if (paging && cursor === null) return Response.json({ items: [], next: 'next-page' });
      await holdPage.promise;
      return Response.json({ items: [] });
    },
  });
  const actor = userEvent.setup();
  render(<SharedAgentNavigation client={client} onNavigate={vi.fn()} />);
  if (paging) await actor.click(await screen.findByRole('button', { name: 'Next Agents' }));
  const expected = paging ? [null, 'next-page'] : [null];
  await waitFor(() => expect(cursors).toEqual(expected));
  const refresh = screen.getByRole('button', { name: 'Refresh Agents' });
  const disabledWhileLoading = refresh.getAttribute('aria-disabled');
  await actor.click(refresh);
  await act(async () => holdPage.resolve());
  expect(await screen.findByText('No shared tasks')).toBeVisible();
  await waitFor(() => expect(refresh).not.toHaveAttribute('aria-disabled', 'true'));
  expect(cursors).toEqual(expected);
  expect(disabledWhileLoading).toBe('true');
});

it('returns pager focus to Refresh when the only cursor disappears', async () => {
  let next = 'next-page';
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async () => Response.json({ items: [], next: next || undefined }),
  });
  const actor = userEvent.setup();
  render(<SharedAgentNavigation client={client} onNavigate={vi.fn()} />);
  const previous = await screen.findByRole('button', { name: 'Previous Agents' });
  const forward = screen.getByRole('button', { name: 'Next Agents' });
  expect(previous).toBeDisabled();
  next = '';
  await actor.click(forward);
  expect(await screen.findByRole('button', { name: 'Previous Agents' })).toBeEnabled();
  await actor.click(screen.getByRole('button', { name: 'Previous Agents' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Refresh Agents' })).toHaveFocus());
  expect(screen.queryByRole('group', { name: 'Task pages' })).not.toBeInTheDocument();
});

it('removes retained task rows when a refresh confirms access was revoked', async () => {
  let revoked = false;
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      if (new URL(String(input)).pathname !== '/api/v1/agents/provenance')
        return Response.json({ code: 'temporarily_unavailable' }, { status: 503 });
      return revoked
        ? Response.json({ code: 'forbidden', detail: 'Access revoked' }, { status: 403 })
        : Response.json({ items: [task] });
    },
  });
  render(<SharedAgentNavigation client={client} onNavigate={vi.fn()} />);
  await screen.findByRole('treeitem', { name: /^Shared research/ });
  revoked = true;
  await userEvent.setup().click(screen.getByRole('button', { name: 'Refresh Agents' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Couldn’t load tasks');
  expect(screen.queryByRole('treeitem', { name: /^Shared research/ })).not.toBeInTheDocument();
});

it.each([true, false])(
  'reads visible task outcomes and filters through the authorized list (shared=%s)',
  async (shared) => {
    const requests: URL[] = [];
    const client = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async (input) => {
        const url = new URL(String(input));
        requests.push(url);
        if (url.pathname === '/api/v1/agents/provenance')
          return Response.json({
            items: [task, { ...task, agent_id: 'agt_stopping', status: 'stopping' }],
          });
        return Response.json({ code: 'temporarily_unavailable' }, { status: 503 });
      },
    });
    const onNavigate = vi.fn();
    render(
      <SharedAgentNavigation
        client={client}
        shared={shared}
        organization={shared ? undefined : 'research'}
        statusFilter="completed"
        onNavigate={onNavigate}
      />,
    );
    expect(
      within(await screen.findByRole('treeitem', { name: /^Shared research/ })).getByText(
        'Turn ended',
      ),
    ).toBeVisible();
    expect(requests[0]?.searchParams.get('task_status')).toBe('completed');
    expect(screen.getAllByRole('treeitem')).toHaveLength(1);
    expect(requests.some((url) => url.pathname.includes('agt_stopping'))).toBe(false);
    expect(requests.some((url) => /transcript|conversation|events/.test(url.pathname))).toBe(false);
    await userEvent.setup().click(screen.getByRole('link', { name: /^Shared research/ }));
    expect(onNavigate).toHaveBeenCalledWith({ kind: 'agent', agentId: 'agt_shared_task' });
  },
);

it('uses neutral status copy for a shared Agent with a future status', async () => {
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      if (new URL(String(input)).pathname !== '/api/v1/agents/provenance')
        return Response.json({ code: 'temporarily_unavailable' }, { status: 503 });
      return Response.json({ items: [{ ...task, status: 'future_agent_state' }] });
    },
  });
  render(<SharedAgentNavigation client={client} onNavigate={vi.fn()} />);
  const row = await screen.findByRole('treeitem', { name: /^Shared research/ });
  expect(within(row).getByText('Status unavailable')).toBeVisible();
  expect(row).not.toHaveAccessibleName(/future_agent_state/);
});

it('retains shared tasks on a transient refresh failure, disables stale navigation, and recovers on retry', async () => {
  let failing = false;
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      if (new URL(String(input)).pathname !== '/api/v1/agents/provenance')
        return Response.json({ code: 'temporarily_unavailable' }, { status: 503 });
      if (failing) throw new TypeError('Connection lost');
      return Response.json({ items: [task] });
    },
  });
  const onNavigate = vi.fn();
  const user = userEvent.setup();
  render(<SharedAgentNavigation client={client} onNavigate={onNavigate} />);
  await screen.findByRole('treeitem', { name: /^Shared research/ });
  failing = true;
  await user.click(screen.getByRole('button', { name: 'Refresh Agents' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Couldn’t refresh tasks');
  const retained = screen.getByRole('treeitem', { name: /^Shared research/ });
  expect(retained).toBeVisible();
  expect(retained).toHaveAttribute('aria-disabled', 'true');
  expect(retained.querySelector('[data-state]')).toBeNull();
  retained.focus();
  await user.keyboard('{Enter}');
  expect(onNavigate).not.toHaveBeenCalled();
  failing = false;
  await user.click(screen.getByRole('button', { name: 'Refresh Agents' }));
  await waitFor(() =>
    expect(screen.getByRole('treeitem', { name: /^Shared research/ })).not.toHaveAttribute(
      'aria-disabled',
      'true',
    ),
  );
  await user.click(screen.getByRole('link', { name: /^Shared research/ }));
  expect(onNavigate).toHaveBeenCalledWith({ kind: 'agent', agentId: 'agt_shared_task' });
});

it('uses the authorized detail title even when the inventory retains a creation placeholder', async () => {
  let title: string | undefined = 'Current shared title';
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const path = new URL(String(input)).pathname;
      if (path === '/api/v1/agents/provenance')
        return Response.json({ items: [{ ...task, title: 'New Agent' }] });
      if (path === '/api/v1/agents/agt_shared_task')
        return Response.json({
          access: 'shared',
          id: task.agent_id,
          status: task.status,
          title,
          created_at: task.created_at,
          updated_at: task.updated_at,
        });
      return Response.json({ code: 'not_found' }, { status: 404 });
    },
  });
  const user = userEvent.setup();
  render(<SharedAgentNavigation client={client} onNavigate={vi.fn()} />);
  expect(await screen.findByRole('treeitem', { name: /^Current shared title/ })).toBeVisible();
  title = 'Renamed shared title';
  await user.click(screen.getByRole('button', { name: 'Refresh Agents' }));
  expect(await screen.findByRole('treeitem', { name: /^Renamed shared title/ })).toBeVisible();
  title = undefined;
  await user.click(screen.getByRole('button', { name: 'Refresh Agents' }));
  expect(await screen.findByRole('treeitem', { name: /^Untitled task/ })).toBeVisible();
  expect(screen.queryByText('New Agent')).not.toBeInTheDocument();
});

it.each([403, 404])('withdraws a row refused after the inventory read (%s)', async (status) => {
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const path = new URL(String(input)).pathname;
      if (path === '/api/v1/agents/provenance')
        return Response.json({ items: [task, { ...task, agent_id: 'agt_shared_z' }] });
      if (path === '/api/v1/agents/agt_shared_task')
        return Response.json(
          { code: 'resource_not_found', detail: 'Agent unavailable' },
          { status },
        );
      if (path === '/api/v1/agents/agt_shared_z')
        return Response.json({
          access: 'shared',
          id: 'agt_shared_z',
          status: task.status,
          title: 'Still authorized',
          created_at: task.created_at,
          updated_at: task.updated_at,
        });
      return Response.json({ code: 'not_found' }, { status: 404 });
    },
  });
  render(<SharedAgentNavigation client={client} onNavigate={vi.fn()} />);
  expect(await screen.findByRole('treeitem', { name: /^Still authorized/ })).toBeVisible();
  expect(screen.queryByRole('treeitem', { name: /^Shared research/ })).not.toBeInTheDocument();
});

it('keeps a slow authorized inventory when optional title enrichment reaches the overall deadline', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] });
  try {
    const pointReads = vi.fn();
    const client = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async (input) => {
        const path = new URL(String(input)).pathname;
        if (path === '/api/v1/agents/provenance') {
          await new Promise((resolve) => setTimeout(resolve, 10_500));
          return Response.json({ items: [task] });
        }
        if (path === '/api/v1/agents/agt_shared_task') {
          pointReads();
          return new Promise<Response>(() => {});
        }
        return Response.json({ code: 'not_found' }, { status: 404 });
      },
    });
    render(<SharedAgentNavigation client={client} onNavigate={vi.fn()} />);
    await act(async () => vi.advanceTimersByTimeAsync(10_500));
    expect(pointReads).toHaveBeenCalledOnce();
    await act(async () => vi.advanceTimersByTimeAsync(1500));
    expect(screen.getByRole('treeitem', { name: /^Shared research/ })).toBeVisible();
    await act(async () => vi.advanceTimersByTimeAsync(3_000));
    expect(screen.getByRole('treeitem', { name: /^Shared research/ })).toBeVisible();
  } finally {
    vi.useRealTimers();
  }
});

it('shows pending access during enrichment and refresh, and unavailable after transient failure', async () => {
  const pendingAccess: ((response: Response) => void)[] = [];
  let holdRefresh: ((outcome: Response | Error) => void) | undefined;
  let provenanceReads = 0;
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const { pathname } = new URL(String(input));
      if (pathname === '/api/v1/agents/provenance') {
        provenanceReads += 1;
        if (provenanceReads === 1) return Response.json({ items: [task] });
        return new Promise<Response>((resolve, reject) => {
          holdRefresh = (outcome) =>
            outcome instanceof Error ? reject(outcome) : resolve(outcome);
        });
      }
      if (pathname === '/api/v1/resource-access/agent/agt_shared_task') {
        return new Promise<Response>((resolve) => {
          pendingAccess.push(resolve);
        });
      }
      return Response.json({ code: 'temporarily_unavailable' }, { status: 503 });
    },
  });
  render(<SharedAgentNavigation client={client} onNavigate={vi.fn()} />);
  const row = await screen.findByRole('treeitem', { name: /^Shared research/ });
  const tree = screen.getByRole('tree', { name: 'Shared Agents' });
  await waitFor(() => expect(pendingAccess).toHaveLength(1));
  expect(tree).toHaveAttribute('aria-busy', 'true');
  expect(within(row).getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();

  await act(async () =>
    pendingAccess.splice(0).forEach((resolve) =>
      resolve(
        Response.json({
          owner: { kind: 'person', is_current_person: false },
          capabilities: ['view_details'],
          revalidate_at: null,
          policy_revision: 1,
        }),
      ),
    ),
  );
  await waitFor(() =>
    expect(within(row).getByText('Owner: Personal owner · Your access: View only')).toBeVisible(),
  );
  expect(tree).not.toHaveAttribute('aria-busy');

  await userEvent.setup().click(screen.getByRole('button', { name: 'Refresh Agents' }));
  await waitFor(() => expect(holdRefresh).toBeDefined());
  expect(within(row).getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
  expect(screen.queryByText(/Personal owner/)).not.toBeInTheDocument();
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();

  await act(async () => holdRefresh?.(new TypeError('Connection lost')));
  expect(await screen.findByRole('alert')).toBeVisible();
  expect(within(row).getByText('Owner: Unavailable · Your access: Unavailable')).toBeVisible();
  expect(tree).not.toHaveAttribute('aria-busy');
});
