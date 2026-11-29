import { act, render, screen, waitFor } from '@testing-library/react';
import { createClient, type EffectiveAccess } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { ResourceAccessDetails, ResourceAccessSummary } from './ResourceAccessSummary';
import { useAccessSummaries } from './useAccessSummaries';
import { accessRole } from './accessSummary';
import type { ResourceViewsClient } from './client';

const view: EffectiveAccess = {
  owner: { kind: 'organization', organization_id: 'private-org-id' },
  capabilities: ['view_details', 'view_history', 'view_artifacts'],
  revalidate_at: null,
  policy_revision: 1,
};

it('uses effective permissions for an organization admin with a view-only grant', async () => {
  const fetch = vi.fn(async (input: RequestInfo | URL) => {
    expect(new URL(String(input)).pathname).toBe('/api/v1/organizations');
    return Response.json({
      items: [
        {
          id: 'private-org-id',
          role: 'admin',
          display_name: 'Research team',
        },
      ],
    });
  });
  const client = createClient({ baseUrl: 'https://fixture.invalid', fetch });
  render(<ResourceAccessDetails client={client} access={view} />);
  expect(
    await screen.findByText('Owner: Research team · Your access: View only'),
  ).toBeInTheDocument();
  expect(screen.queryByText(/private-org-id|Resource admin/)).not.toBeInTheDocument();
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(String(fetch.mock.calls[0]?.[0])).toContain('/organizations');
});

it('shows safe personal ownership and only claims management allowed by current capabilities', () => {
  const client = createClient({ baseUrl: 'https://fixture.invalid', fetch: vi.fn() });
  const access: EffectiveAccess = { ...view, owner: { kind: 'person', is_current_person: false } };
  const rendered = render(<ResourceAccessDetails client={client} access={access} />);
  expect(screen.getByText('Owner: Personal owner · Your access: View only')).toBeInTheDocument();
  rendered.rerender(
    <ResourceAccessDetails
      client={client}
      access={{
        ...access,
        owner: { kind: 'person', is_current_person: true },
        capabilities: ['view_details', 'manage_sharing'],
      }}
    />,
  );
  expect(screen.getByText('Owner: You · Your access: Owner')).toBeInTheDocument();
  expect(accessRole({ ...access, capabilities: ['view_details', 'interact'] })).toBe(
    'Can interact',
  );
  expect(accessRole({ ...access, capabilities: ['view_details', 'operate_agent'] })).toBe(
    'Agent operator',
  );
  expect(accessRole({ ...access, capabilities: ['view_details', 'manage_sandbox'] })).toBe(
    'Sandbox manager',
  );
});

function Inventory({
  client,
  ids,
  scope = '',
}: {
  client: ResourceViewsClient;
  ids: string[];
  scope?: string;
}) {
  const summaries = useAccessSummaries(client, 'agent', ids, scope);
  return (
    <div>
      {ids.map((id) => (
        <div key={id} data-testid={id}>
          <ResourceAccessSummary value={summaries.get(id)} />
        </div>
      ))}
    </div>
  );
}

it('bounds visible-row policy reads to four and never requests parents or private directories', async () => {
  const pending: (() => void)[] = [];
  let active = 0;
  let peak = 0;
  const paths: string[] = [];
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      paths.push(new URL(String(input)).pathname);
      active += 1;
      peak = Math.max(peak, active);
      await new Promise<void>((resolve) => pending.push(resolve));
      active -= 1;
      return Response.json({ ...view, owner: { kind: 'person', is_current_person: false } });
    },
  });
  render(
    <Inventory client={client} ids={Array.from({ length: 8 }, (_, i) => `agent${String(i)}`)} />,
  );
  await waitFor(() => expect(pending).toHaveLength(4));
  expect(screen.getAllByText('Checking access…')).toHaveLength(8);
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();
  await act(async () => pending.splice(0).forEach((resolve) => resolve()));
  await waitFor(() => expect(pending).toHaveLength(4));
  expect(screen.getAllByText('Checking access…')).toHaveLength(8);
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();
  await act(async () => pending.splice(0).forEach((resolve) => resolve()));
  await waitFor(() =>
    expect(screen.getAllByText('Owner: Personal owner · Your access: View only')).toHaveLength(8),
  );
  expect(screen.queryByText('Checking access…')).not.toBeInTheDocument();
  expect(peak).toBe(4);
  expect(paths).toHaveLength(8);
  expect(paths.every((path) => path.startsWith('/api/v1/resource-access/agent/'))).toBe(true);
});

it('clears current roles immediately into pending on scope change and shows unavailable only after revocation settles', async () => {
  let revoked = false;
  let settleRevoked: (() => void) | undefined;
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async () => {
      if (!revoked)
        return Response.json({ ...view, owner: { kind: 'person', is_current_person: false } });
      await new Promise<void>((resolve) => {
        settleRevoked = resolve;
      });
      return Response.json(
        { code: 'resource_not_found', detail: 'Access removed' },
        { status: 404 },
      );
    },
  });
  const rendered = render(<Inventory client={client} ids={['agent']} scope="first" />);
  await screen.findByText('Owner: Personal owner · Your access: View only');
  revoked = true;
  rendered.rerender(<Inventory client={client} ids={['agent']} scope="second" />);
  expect(screen.queryByText(/Personal owner/)).not.toBeInTheDocument();
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();
  expect(screen.getByText('Checking access…')).toHaveAttribute('aria-busy', 'true');
  await waitFor(() => expect(settleRevoked).toBeDefined());
  await act(async () => settleRevoked?.());
  await waitFor(() =>
    expect(screen.getByText('Owner: Unavailable · Your access: Unavailable')).toBeInTheDocument(),
  );
  expect(screen.queryByText('Checking access…')).not.toBeInTheDocument();
});

it('separates pending enrichment from completed per-resource failures', async () => {
  const pending: (() => void)[] = [];
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const path = new URL(String(input)).pathname;
      await new Promise<void>((resolve) => pending.push(resolve));
      if (path.endsWith('/agent-ok'))
        return Response.json({
          ...view,
          owner: { kind: 'person', is_current_person: true },
          capabilities: ['view_details', 'manage_sharing'],
        });
      if (path.endsWith('/agent-no-details'))
        return Response.json({
          ...view,
          owner: { kind: 'person', is_current_person: false },
          capabilities: [],
        });
      throw new TypeError('Network failure');
    },
  });
  render(<Inventory client={client} ids={['agent-ok', 'agent-no-details', 'agent-failed']} />);
  await waitFor(() => expect(pending).toHaveLength(3));
  expect(screen.getAllByText('Checking access…')).toHaveLength(3);
  expect(screen.queryByText(/Unavailable/)).not.toBeInTheDocument();
  await act(async () => pending.splice(0).forEach((resolve) => resolve()));
  await waitFor(() =>
    expect(screen.getByTestId('agent-ok')).toHaveTextContent('Owner: You · Your access: Owner'),
  );
  expect(screen.getByTestId('agent-no-details')).toHaveTextContent(
    'Owner: Unavailable · Your access: Unavailable',
  );
  expect(screen.getByTestId('agent-failed')).toHaveTextContent(
    'Owner: Unavailable · Your access: Unavailable',
  );
  expect(screen.getByTestId('agent-failed').firstElementChild).not.toHaveAttribute('aria-busy');
});

it('renders explicit pending, ready, and fail-closed unavailable states in compact mode', () => {
  const rendered = render(<ResourceAccessSummary compact value={{ status: 'pending' }} />);
  const pendingNode = screen.getByText('Checking access…');
  expect(pendingNode).toHaveAttribute('aria-busy', 'true');
  expect(pendingNode).toHaveAttribute('title', 'Checking access…');
  rendered.rerender(
    <ResourceAccessSummary
      compact
      value={{ status: 'ready', summary: { owner: 'You', role: 'Owner' } }}
    />,
  );
  const readyNode = screen.getByText('Owner: You · Your access: Owner');
  expect(readyNode).not.toHaveAttribute('aria-busy');
  expect(readyNode).toHaveAttribute('title', 'Owner: You · Your access: Owner');
  rendered.rerender(<ResourceAccessSummary compact />);
  const unavailableNode = screen.getByText('Owner: Unavailable · Your access: Unavailable');
  expect(unavailableNode).not.toHaveAttribute('aria-busy');
  expect(unavailableNode).toHaveAttribute('title', 'Owner: Unavailable · Your access: Unavailable');
});
