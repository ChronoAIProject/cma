import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import { AgentInventory } from './AgentInventory';
import { AgentInventoryRefreshProvider } from './AgentInventoryRefresh';
import { SharedAgentNavigation } from './SharedAgentNavigation';
import { chooseOption } from '../test/select';
import { WIRE_AGENT } from '../test/rest';

const access = {
  owner: { kind: 'person', is_current_person: true },
  capabilities: ['view_details', 'manage_sharing'],
  revalidate_at: null,
  policy_revision: 0,
};

const row = {
  agent_id: 'agt_1',
  title: 'Retained investigation',
  status: 'deleted',
  created_at: '2026-09-01T00:00:00Z',
  updated_at: '2026-09-02T00:00:00Z',
  creation_origin: 'manual',
  channel_usage: { active: true, has_history: true, first_used_at: null, last_used_at: null },
};

it('retries both Shared Agent queries from the inventory error and leaves other scopes alone', async () => {
  let available = false;
  const reads: URLSearchParams[] = [];
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const url = new URL(String(input));
      if (url.pathname.startsWith('/api/v1/resource-access/agent/'))
        return Response.json({ ...access, owner: { kind: 'person', is_current_person: false } });
      if (url.pathname.endsWith('/organizations')) return Response.json({ items: [] });
      if (url.pathname.endsWith(`/agents/${row.agent_id}`))
        return Response.json({ ...WIRE_AGENT, id: row.agent_id, title: row.title });
      if (!url.pathname.endsWith('/agents/provenance'))
        throw new Error(`Unexpected fixture request ${url.pathname}`);
      reads.push(url.searchParams);
      return available
        ? Response.json({ items: [{ ...row, status: 'ready' }] })
        : Response.json({ code: 'unavailable' }, { status: 503 });
    },
  });
  const onNavigate = vi.fn();
  render(
    <AgentInventoryRefreshProvider>
      <div aria-label="Shared navigation" role="region">
        <SharedAgentNavigation client={client} statusFilter="not_started" onNavigate={onNavigate} />
      </div>
      <div aria-label="Organization navigation" role="region">
        <SharedAgentNavigation
          client={client}
          shared={false}
          organization="shared"
          onNavigate={onNavigate}
        />
      </div>
      <AgentInventory client={client} shared onNavigate={onNavigate} />
    </AgentInventoryRefreshProvider>,
  );
  const inventory = within(screen.getByRole('region', { name: /^Shared tasks$/ }));
  const sidebar = within(screen.getByRole('region', { name: 'Shared navigation' }));
  const organization = within(screen.getByRole('region', { name: 'Organization navigation' }));
  await inventory.findByRole('alert');
  expect(inventory.queryByRole('button', { name: 'Refresh' })).toBeNull();
  await sidebar.findByRole('alert');
  await organization.findByRole('alert');

  reads.length = 0;
  available = true;
  const user = userEvent.setup();
  inventory.getByRole('button', { name: 'Try again' }).focus();
  await user.keyboard('{Enter}');
  await inventory.findByRole('link', { name: row.title });
  expect(inventory.getByRole('button', { name: 'Scope' })).toHaveFocus();
  await user.tab();
  expect(inventory.getByRole('button', { name: 'Creation origin' })).toHaveFocus();
  await sidebar.findByRole('treeitem', { name: new RegExp(row.title) });
  expect(inventory.queryByRole('alert')).not.toBeInTheDocument();
  expect(sidebar.queryByRole('alert')).not.toBeInTheDocument();
  expect(organization.getByRole('alert')).toBeInTheDocument();
  expect(reads.map((query) => query.get('shared'))).toEqual(['true', 'true']);
  expect(reads.map((query) => query.get('task_status'))).toEqual(
    expect.arrayContaining(['not_started', null]),
  );
});

it('offers Personal on an empty shared scope without paging or export', async () => {
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async () => Response.json({ items: [] }),
  });
  const navigate = vi.fn();
  render(<AgentInventory client={client} shared onNavigate={navigate} />);
  const page = screen.getByRole('region', { name: 'Shared tasks' });
  expect(within(page).queryByRole('navigation', { name: 'Breadcrumb' })).toBeNull();
  expect(await within(page).findByText('No shared tasks')).toBeVisible();
  expect(within(page).queryByRole('button', { name: 'Refresh' })).toBeNull();
  expect(within(page).queryByRole('navigation', { name: 'Task pages' })).toBeNull();
  expect(within(page).queryByRole('button', { name: 'Export this page' })).toBeNull();
  await userEvent.click(within(page).getByRole('link', { name: 'Back to Personal' }));
  expect(navigate).toHaveBeenCalledWith({ kind: 'inventory' });
});

it('uses one persistent polite status for successful filters and keeps focus on errors', async () => {
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const url = new URL(String(input));
      if (url.pathname.startsWith('/api/v1/resource-access/agent/')) return Response.json(access);
      if (url.pathname.endsWith('/organizations')) return Response.json({ items: [] });
      if (url.searchParams.get('status') === 'starting') return Response.json({ items: [] });
      if (url.searchParams.get('status') === 'failed')
        return Response.json({ code: 'unavailable' }, { status: 503 });
      return Response.json({ items: [row] });
    },
  });
  render(<AgentInventory client={client} onNavigate={vi.fn()} />);
  const user = userEvent.setup();
  const status = await screen.findByText('Showing 1 task on this page.');
  expect(status).toHaveAttribute('role', 'status');
  expect(status).toHaveAttribute('aria-live', 'polite');
  const filter = screen.getByRole('button', { name: 'Task status' });

  await chooseOption(user, 'Task status', 'Starting');
  expect(await screen.findByText('No matching tasks')).toBe(status);
  await waitFor(() => expect(filter).toHaveFocus());
  await chooseOption(user, 'Task status', 'Deleted');
  expect(await screen.findByText('Showing 1 task on this page.')).toBe(status);
  await waitFor(() => expect(filter).toHaveFocus());
  await chooseOption(user, 'Task status', 'Needs attention');
  expect(await screen.findByRole('alert')).toBeVisible();
  expect(status).toBeEmptyDOMElement();
  await waitFor(() => expect(filter).toHaveFocus());
});

it('continues through an empty filtered page, preserves the filter, and opens a retained Agent', async () => {
  const queries: URLSearchParams[] = [];
  const fetch = vi.fn(async (input: RequestInfo | URL) => {
    const url = new URL(String(input));
    if (url.pathname.startsWith('/api/v1/resource-access/agent/')) return Response.json(access);
    if (url.pathname.endsWith('/organizations')) return Response.json({ items: [] });
    queries.push(url.searchParams);
    if (url.searchParams.get('creation_origin') === 'manual' && !url.searchParams.has('cursor'))
      return Response.json({ items: [], next: 'agt_0' });
    return Response.json({ items: [row] });
  });
  const client = createClient({ baseUrl: 'https://fixture.invalid', fetch });
  const navigate = vi.fn();
  render(<AgentInventory client={client} onNavigate={navigate} />);
  const user = userEvent.setup();
  await screen.findByRole('link', { name: row.title });
  await chooseOption(user, 'Creation origin', 'Created manually');
  await chooseOption(user, 'Channel activity', 'Currently linked to a channel');
  expect(await screen.findByText('No matching tasks')).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Next' }));
  await screen.findByRole('link', { name: row.title });
  expect(queries.at(-1)?.get('creation_origin')).toBe('manual');
  expect(queries.at(-1)?.get('channel_active')).toBe('true');
  expect(queries.at(-1)?.get('cursor')).toBe('agt_0');
  expect(screen.getByRole('button', { name: 'Next' })).toBeDisabled();
  expect(
    within(screen.getByRole('list', { name: 'Tasks in this scope' })).getByText('Deleted'),
  ).toBeInTheDocument();
  expect(screen.getByText('Linked to a channel')).toBeInTheDocument();
  await user.click(screen.getByRole('link', { name: row.title }));
  expect(navigate).toHaveBeenCalledWith({ kind: 'agent', agentId: 'agt_1' });
});

it('clears old scope rows immediately and ignores an aborted late page', async () => {
  let finish: ((response: Response) => void) | undefined;
  const fetch = vi.fn(async (input: RequestInfo | URL) => {
    const url = new URL(String(input));
    if (url.pathname.startsWith('/api/v1/resource-access/agent/')) return Response.json(access);
    if (url.pathname.endsWith('/organizations'))
      return Response.json({ items: [{ id: 'org', role: 'viewer', display_name: 'Research' }] });
    if (url.searchParams.has('organization'))
      return new Promise<Response>((resolve) => {
        finish = resolve;
      });
    return Response.json({ items: [row] });
  });
  const client = createClient({ baseUrl: 'https://fixture.invalid', fetch });
  const navigate = vi.fn();
  const view = render(<AgentInventory client={client} onNavigate={navigate} />);
  await screen.findByRole('link', { name: row.title });
  view.rerender(<AgentInventory client={client} organization="org" onNavigate={navigate} />);
  expect(screen.queryByText(row.title)).not.toBeInTheDocument();
  await waitFor(() => expect(finish).toBeDefined());
  view.rerender(<AgentInventory client={client} onNavigate={navigate} />);
  await screen.findByRole('link', { name: row.title });
  await act(async () =>
    finish?.(Response.json({ items: [{ ...row, title: 'Old organization' }] })),
  );
  expect(screen.queryByText('Old organization')).not.toBeInTheDocument();
});

it('keeps personal inventory usable during an organization outage and clears refused pages', async () => {
  let revoked = false;
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const url = new URL(String(input));
      if (url.pathname.startsWith('/api/v1/resource-access/agent/')) return Response.json(access);
      if (url.pathname.endsWith('/organizations'))
        return Response.json(
          { code: 'organization_authority_unavailable', detail: 'Try again later' },
          { status: 503 },
        );
      return revoked
        ? Response.json({ code: 'resource_not_found', detail: 'Access removed' }, { status: 404 })
        : Response.json({ items: [row] });
    },
  });
  render(<AgentInventory client={client} onNavigate={vi.fn()} />);
  await screen.findByRole('link', { name: row.title });
  expect(await screen.findByText(/Organization choices are unavailable/)).toBeInTheDocument();
  revoked = true;
  await userEvent.setup().click(screen.getByRole('button', { name: 'Refresh' }));
  expect(screen.queryByText(row.title)).not.toBeInTheDocument();
  expect(await screen.findByRole('alert')).toHaveTextContent('Couldn’t load tasks');
});

it('clears the displayed page when export is refused, before the follow-up read completes', async () => {
  let reads = 0;
  let finish: ((response: Response) => void) | undefined;
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      if (new URL(String(input)).pathname.startsWith('/api/v1/resource-access/agent/'))
        return Response.json(access);
      if (new URL(String(input)).pathname.endsWith('/organizations'))
        return Response.json({ items: [] });
      reads += 1;
      if (reads === 1) return Response.json({ items: [row] });
      if (reads === 2)
        return Response.json(
          { code: 'resource_not_found', detail: 'Access removed' },
          { status: 404 },
        );
      return new Promise<Response>((resolve) => {
        finish = resolve;
      });
    },
  });
  render(<AgentInventory client={client} onNavigate={vi.fn()} />);
  await screen.findByRole('link', { name: row.title });
  await userEvent.setup().click(screen.getByRole('button', { name: 'Export this page' }));
  await waitFor(() => expect(finish).toBeDefined());
  expect(screen.queryByText(row.title)).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Export this page' })).not.toBeInTheDocument();
  await act(async () =>
    finish?.(
      Response.json({ code: 'resource_not_found', detail: 'Access removed' }, { status: 404 }),
    ),
  );
  expect(await screen.findByRole('alert')).toHaveTextContent('Couldn’t load tasks');
});

it('uses the shared aggregate for filters and fresh exports and keeps organization IDs distinct', async () => {
  const calls: URL[] = [];
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const url = new URL(String(input));
      if (url.pathname.startsWith('/api/v1/resource-access/agent/')) return Response.json(access);
      if (url.pathname.endsWith('/organizations'))
        return Response.json({
          items: [{ id: 'shared', display_name: 'Named organization', role: 'viewer' }],
        });
      calls.push(url);
      if (calls.length === 3)
        return Response.json(
          { code: 'resource_not_found', detail: 'Shared access removed' },
          { status: 404 },
        );
      if (calls.length > 3) return Response.json({ items: [] });
      return Response.json({ items: [row] });
    },
  });
  const navigate = vi.fn();
  const view = render(<AgentInventory client={client} shared onNavigate={navigate} />);
  await screen.findByRole('link', { name: row.title });
  const user = userEvent.setup();
  await chooseOption(user, 'Creation origin', 'Created manually');
  await screen.findByRole('link', { name: row.title });
  await user.click(screen.getByRole('button', { name: 'Export this page' }));
  await waitFor(() => expect(screen.queryByText(row.title)).not.toBeInTheDocument());
  expect(calls[2]?.searchParams.get('shared')).toBe('true');
  expect(calls[2]?.searchParams.get('creation_origin')).toBe('manual');
  expect(calls.every((url) => !url.searchParams.has('organization'))).toBe(true);
  await chooseOption(user, 'Scope', 'Named organization');
  expect(navigate).toHaveBeenLastCalledWith({ kind: 'inventory', organization: 'shared' });
  view.rerender(<AgentInventory client={client} organization="shared" onNavigate={navigate} />);
  await chooseOption(user, 'Scope', 'Shared');
  expect(navigate).toHaveBeenLastCalledWith({ kind: 'inventory', shared: true });
});

it('shows pending access instead of unavailable while enrichment settles after scope and filter changes', async () => {
  const pendingAccess: ((response: Response) => void)[] = [];
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const url = new URL(String(input));
      if (url.pathname.startsWith('/api/v1/resource-access/agent/')) {
        return new Promise<Response>((resolve) => {
          pendingAccess.push(resolve);
        });
      }
      if (url.pathname.endsWith('/organizations'))
        return Response.json({
          items: [{ id: 'org_research', display_name: 'Research', role: 'viewer' }],
        });
      return Response.json({ items: [{ ...row, status: 'paused' }] });
    },
  });
  const navigate = vi.fn();
  const view = render(<AgentInventory client={client} shared onNavigate={navigate} />);

  // Shared scope: inventory page resolves before resourceAccess.effective.
  await screen.findByRole('link', { name: row.title });
  await waitFor(() => expect(pendingAccess).toHaveLength(1));
  expect(screen.getByRole('list', { name: 'Tasks in this scope' })).toHaveAttribute(
    'aria-busy',
    'true',
  );
  expect(screen.getByText('Checking Agent access…')).toHaveAttribute('role', 'status');
  expect(screen.getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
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
  expect(
    await screen.findByText('Owner: Personal owner · Your access: View only'),
  ).toBeInTheDocument();
  expect(screen.getByRole('list', { name: 'Tasks in this scope' })).not.toHaveAttribute(
    'aria-busy',
  );
  expect(screen.queryByText('Checking access…')).not.toBeInTheDocument();

  // Scope switch: Shared -> Personal resets cleanly into pending without leaking old owner or Unavailable.
  view.rerender(<AgentInventory client={client} onNavigate={navigate} />);
  await screen.findByRole('link', { name: row.title });
  await waitFor(() => expect(pendingAccess).toHaveLength(1));
  expect(screen.queryByText(/Personal owner/)).not.toBeInTheDocument();
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();
  expect(screen.getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
  expect(screen.getByRole('list', { name: 'Tasks in this scope' })).toHaveAttribute(
    'aria-busy',
    'true',
  );

  await act(async () =>
    pendingAccess.splice(0).forEach((resolve) => resolve(Response.json(access))),
  );
  expect(await screen.findByText('Owner: You · Your access: Owner')).toBeInTheDocument();
  expect(screen.getByRole('list', { name: 'Tasks in this scope' })).not.toHaveAttribute(
    'aria-busy',
  );

  // Filter switches (Creation origin + Agent status) returning the same Agent ID re-enter pending cleanly.
  const user = userEvent.setup();
  await chooseOption(user, 'Creation origin', 'Created manually');
  await screen.findByRole('link', { name: row.title });
  await waitFor(() => expect(pendingAccess).toHaveLength(1));
  expect(screen.queryByText(/Owner: You/)).not.toBeInTheDocument();
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();
  expect(screen.getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
  await act(async () =>
    pendingAccess.splice(0).forEach((resolve) => resolve(Response.json(access))),
  );
  expect(await screen.findByText('Owner: You · Your access: Owner')).toBeInTheDocument();

  await chooseOption(user, 'Task status', 'Paused');
  await screen.findByRole('link', { name: row.title });
  await waitFor(() => expect(pendingAccess).toHaveLength(1));
  expect(screen.queryByText(/Owner: You/)).not.toBeInTheDocument();
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();
  expect(screen.getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
  await act(async () =>
    pendingAccess.splice(0).forEach((resolve) => resolve(Response.json(access))),
  );
  expect(await screen.findByText('Owner: You · Your access: Owner')).toBeInTheDocument();

  // Scope switch: Personal -> Organization keeps access pending until org metadata resolves.
  view.rerender(
    <AgentInventory client={client} organization="org_research" onNavigate={navigate} />,
  );
  await screen.findByRole('link', { name: row.title });
  await waitFor(() => expect(pendingAccess).toHaveLength(1));
  expect(screen.queryByText(/Owner: You/)).not.toBeInTheDocument();
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();
  expect(screen.getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
  await act(async () =>
    pendingAccess.splice(0).forEach((resolve) =>
      resolve(
        Response.json({
          owner: { kind: 'organization', organization_id: 'org_research' },
          capabilities: ['view_details', 'interact'],
          revalidate_at: null,
          policy_revision: 1,
        }),
      ),
    ),
  );
  expect(
    await screen.findByText('Owner: Research · Your access: Can interact'),
  ).toBeInTheDocument();
  expect(screen.getByRole('list', { name: 'Tasks in this scope' })).not.toHaveAttribute(
    'aria-busy',
  );
});

it('renders unavailable only after access enrichment completes with a failure or denial', async () => {
  const second = { ...row, agent_id: 'agt_2', title: 'Denied investigation' };
  const pending = new Map<string, (outcome: Response | Error) => void>();
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const url = new URL(String(input));
      if (url.pathname.startsWith('/api/v1/resource-access/agent/')) {
        const id = url.pathname.split('/').at(-1)!;
        return new Promise<Response>((resolve, reject) => {
          pending.set(id, (outcome) =>
            outcome instanceof Error ? reject(outcome) : resolve(outcome),
          );
        });
      }
      if (url.pathname.endsWith('/organizations')) return Response.json({ items: [] });
      return Response.json({ items: [row, second] });
    },
  });
  render(<AgentInventory client={client} onNavigate={vi.fn()} />);
  const okCard = (await screen.findByRole('link', { name: row.title })).closest('li')!;
  const deniedCard = screen.getByRole('link', { name: second.title }).closest('li')!;
  await waitFor(() => expect(pending.size).toBe(2));

  expect(within(okCard).getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
  expect(within(deniedCard).getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();

  await act(async () => {
    pending.get('agt_1')?.(Response.json(access));
    pending.get('agt_2')?.(
      Response.json({ code: 'resource_not_found', detail: 'Access removed' }, { status: 404 }),
    );
  });

  await waitFor(() =>
    expect(within(okCard).getByText('Owner: You · Your access: Owner')).toBeInTheDocument(),
  );
  expect(
    within(deniedCard).getByText('Owner: Unavailable · Your access: Unavailable'),
  ).toBeInTheDocument();
  expect(screen.getByRole('list', { name: 'Tasks in this scope' })).not.toHaveAttribute(
    'aria-busy',
  );
});
