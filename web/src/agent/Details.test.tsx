import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { createRestWebClient } from '../api/rest';
import type { AgentFilesClient } from '../api/agentFiles';
import type { ResourceViewsClient } from '../resources/client';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { NamedReferences } from '../test/references';
import { restTransport, WIRE_AGENT_RESOURCES, wireRevision, wireSandboxUsage } from '../test/rest';
import { AgentDetails } from './Details';

it.each(['public', 'internal'] as const)(
  'shows the Sandbox allocation without reading the %s profile revision',
  async (kind) => {
    const http = restTransport();
    const profile = {
      ...AGENT_DETAIL.sandbox.profile,
      id: 'sbp_' + (kind === 'public' ? 'a' : 'b').repeat(32),
    };
    const detail = { ...AGENT_DETAIL, sandbox: { ...AGENT_DETAIL.sandbox, profile } };
    const resources = `/api/v1/agents/${detail.id}/resources`;
    const allocation = `/api/v1/usage/sandboxes/${detail.sandbox.id}`;
    const revision = `/api/v1/sandbox-profiles/${profile.id}/revisions/${profile.revision}`;
    http.fetch.mockImplementation(async (url) => {
      if (url === resources)
        return Response.json({
          ...WIRE_AGENT_RESOURCES,
          cpu_millis_limit: null,
          memory_bytes_limit: null,
        });
      if (url === allocation) return Response.json(wireSandboxUsage(detail.sandbox.id));
      if (url === revision && kind === 'public')
        return Response.json({
          ...wireRevision('sandbox'),
          profile_id: profile.id,
          digest: profile.digest,
        });
      return Response.json({ code: 'not_found' }, { status: 404 });
    });
    const client = {
      ...createRestWebClient(http.sdk),
      readAgentSkills: async () => ({ pending: false, can_install: false, items: [] }),
    };
    render(
      <CmaClientProvider client={client}>
        <AgentDetails
          detail={detail}
          availability={{ state: 'live', runtimeVersion: 'runtime-one' }}
          open
        />
      </CmaClientProvider>,
    );
    expect(await screen.findByText('RAM · 1 GiB / 4 GiB configured')).toBeVisible();
    expect(http.fetch.mock.calls.map(([url]) => url)).toEqual([resources, allocation]);
  },
);

it('shows the recorded checkout and source commits separately from the requested repository ref', async () => {
  render(
    <CmaClientProvider client={agentClient()}>
      <AgentDetails
        detail={{
          ...AGENT_DETAIL,
          workspace: {
            ...AGENT_DETAIL.workspace,
            resolvedCommit: 'b'.repeat(40),
            source: {
              type: 'repository_snapshot',
              url: 'https://github.com/example/project',
              reference: 'proof/fixed',
              source_commit: 'a'.repeat(40),
            },
          },
        }}
        open
      />
    </CmaClientProvider>,
  );
  expect(await screen.findByText('Checkout commit')).toBeVisible();
  expect(screen.getByText('b'.repeat(40))).toBeVisible();
  expect(screen.getByText('Source commit')).toBeVisible();
  expect(screen.getByText('a'.repeat(40))).toBeVisible();
  expect(screen.getByText('proof/fixed')).toBeVisible();
});

it('summarises service access read-only beside skills without duplicating composer settings', async () => {
  const readAgentSettings = vi.fn();
  const client = agentClient({ readAgentSettings });
  render(
    <CmaClientProvider client={client}>
      <NamedReferences>
        <AgentDetails detail={{ ...AGENT_DETAIL, reach: ['ornn-api', 'github'] }} open />
      </NamedReferences>
    </CmaClientProvider>,
  );
  const panel = within(screen.getByRole('complementary', { name: 'Agent details' }));
  expect(panel.queryByLabelText('Model')).not.toBeInTheDocument();
  expect(panel.queryByLabelText('Reasoning effort')).not.toBeInTheDocument();
  expect(panel.queryByLabelText('Permission mode')).not.toBeInTheDocument();
  expect(panel.queryByRole('group', { name: 'Agent key scope' })).not.toBeInTheDocument();
  expect(panel.queryByRole('checkbox')).not.toBeInTheDocument();
  expect(panel.queryByRole('button', { name: /Save scope/ })).not.toBeInTheDocument();
  await screen.findByRole('link', { name: 'GitHub' });
  const services = within(panel.getByRole('list', { name: 'Services this Agent can use' }));
  expect(services.getAllByRole('listitem').map((item) => item.textContent)).toEqual([
    'chrono-llm-publicRequired',
    'ornn-apiRequired',
    'GI GitHub',
  ]);
  for (const required of services.getAllByText('Required')) {
    expect(required).toHaveClass('agent-details__required');
    expect(required.closest('.badge')).toBeNull();
  }
  expect(panel.getByRole('link', { name: 'Manage on Sandbox' })).toHaveAttribute(
    'href',
    '/sandboxes/sbx_1?tab=tools',
  );
  expect(panel.getAllByRole('heading').map((heading) => heading.textContent)).toEqual([
    'Details',
    'Sandbox machine',
    'Agent key scope',
    'Service access',
    'Skills',
  ]);
  expect(panel.queryByText(AGENT_DETAIL.workspace.path)).not.toBeInTheDocument();
  expect(panel.queryByText(AGENT_DETAIL.worktree.branch)).not.toBeInTheDocument();
  expect(panel.queryByRole('button', { name: 'Stop' })).not.toBeInTheDocument();
  expect(panel.queryByRole('button', { name: 'Delete' })).not.toBeInTheDocument();
  expect(readAgentSettings).not.toHaveBeenCalled();
});

it('opens a read-only GitHub inventory from Service access on demand', async () => {
  const target = {
    type: 'agent_service_access',
    id: AGENT_DETAIL.id,
    services: ['chrono-llm-public', 'ornn-api', 'api-github'],
  };
  const checked_at = '2026-01-01T00:00:00Z';
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(
      Response.json({
        owner: 'owner',
        github: { manage_url: 'https://identity.example/keys', connections: [] },
      }),
    )
    .mockResolvedValueOnce(
      Response.json({
        owner: 'owner',
        ux_v1: {
          target,
          checked_at,
          inventory: {
            status: 'complete',
            connections: [
              {
                id: 'grant',
                label: 'Work GitHub',
                checked_at,
                state: 'active',
                source: 'unknown',
                reported_scopes: ['repo'],
                observed_scopes: null,
              },
            ],
          },
          binding: {
            state: 'applied',
            applied_connection_id: 'grant',
            scope_revision: 2,
            credential_generation: 4,
          },
          actions: {
            can_preview: false,
            can_approve_exact_connection: true,
            can_replace_retained_task_connection: false,
          },
        },
      }),
    );
  vi.stubGlobal('fetch', fetch);
  try {
    render(
      <CmaClientProvider client={agentClient()}>
        <NamedReferences>
          <AgentDetails detail={{ ...AGENT_DETAIL, reach: ['api-github'] }} viewerId="owner" open />
        </NamedReferences>
      </CmaClientProvider>,
    );
    expect(fetch).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole('button', { name: 'View GitHub connections' }));
    const card = within(await screen.findByRole('region', { name: 'GitHub connections' }));
    expect(await card.findByText('No GitHub connections were found for this task.')).toBeVisible();
    expect(card.getByText('The current GitHub connection could not be confirmed.')).toBeVisible();
    expect(card.queryByRole('radio')).not.toBeInTheDocument();
    expect(fetch).toHaveBeenCalledExactlyOnceWith(
      '/auth/connections/repository-access',
      expect.objectContaining({
        body: JSON.stringify({ target }),
      }),
    );
    await userEvent.click(card.getByRole('button', { name: 'Refresh GitHub connections' }));
    expect(await card.findByText('Current applied connection · Work GitHub (grant)')).toBeVisible();
    expect(card.getByText('Observed scopes: Unavailable')).toBeVisible();
    expect(card.queryByRole('radio')).not.toBeInTheDocument();
    expect(card.queryByRole('button', { name: /Approve/ })).not.toBeInTheDocument();
    expect(fetch).toHaveBeenCalledTimes(2);
  } finally {
    vi.unstubAllGlobals();
  }
});

describe('reaching the Sandbox page', () => {
  afterEach(() => {
    window.history.replaceState(null, '', '/');
  });
  const draw = (onOpenSandbox?: () => void) =>
    render(
      <CmaClientProvider client={agentClient()}>
        <AgentDetails detail={AGENT_DETAIL} open onOpenSandbox={onOpenSandbox} />
      </CmaClientProvider>,
    );
  const address = () => window.location.pathname + window.location.search + window.location.hash;
  // Console's navigation pushes the bare Sandbox path, as the router does.
  const navigate = vi.fn(() => window.history.pushState(null, '', '/sandboxes/sbx_1'));

  it('opens the Access tab from Manage on Sandbox', async () => {
    draw(navigate);
    await userEvent.click(screen.getByRole('link', { name: 'Manage on Sandbox' }));
    expect(navigate).toHaveBeenCalledOnce();
    expect(address()).toBe('/sandboxes/sbx_1?tab=tools');
  });

  it('opens the Activity tab from Sandbox operation progress', async () => {
    draw(navigate);
    await userEvent.click(screen.getByRole('button', { name: 'Sandbox operation progress' }));
    expect(address()).toBe('/sandboxes/sbx_1#progress');
  });

  it('leaves a modified click, or a drawer without navigation, to the browser', () => {
    navigate.mockClear();
    const view = draw(navigate);
    const link = screen.getByRole('link', { name: 'Manage on Sandbox' });
    expect(fireEvent.click(link, { ctrlKey: true })).toBe(true);
    expect(navigate).not.toHaveBeenCalled();
    view.unmount();
    draw();
    expect(
      screen.queryByRole('button', { name: 'Sandbox operation progress' }),
    ).not.toBeInTheDocument();
    expect(fireEvent.click(screen.getByRole('link', { name: 'Manage on Sandbox' }))).toBe(true);
  });
});

it('focuses the Details heading on open and restores the opener on close', async () => {
  const onClose = vi.fn();
  const client = agentClient();
  const draw = (open: boolean) => (
    <CmaClientProvider client={client}>
      <button>Open details</button>
      <AgentDetails detail={AGENT_DETAIL} open={open} onClose={onClose} />
    </CmaClientProvider>
  );
  const view = render(draw(false));
  const opener = screen.getByRole('button', { name: 'Open details' });
  opener.focus();
  view.rerender(draw(true));
  expect(screen.getByRole('heading', { name: 'Details' })).toHaveFocus();
  await userEvent.click(screen.getByRole('button', { name: 'Close Agent details' }));
  expect(onClose).toHaveBeenCalledOnce();
  view.rerender(draw(false));
  expect(opener).toHaveFocus();
});

it('orders the calm sections and gives every text action the same quiet link', () => {
  // Neither client is read until its action is used, so inert stubs suffice.
  const files = {} as AgentFilesClient;
  const resourceViews = {} as ResourceViewsClient;
  const draw = (open: boolean) => (
    <CmaClientProvider client={agentClient({ files, resourceViews })}>
      <AgentDetails detail={AGENT_DETAIL} open={open} onOpenSandbox={vi.fn()} />
    </CmaClientProvider>
  );
  const view = render(draw(true));
  const panel = within(screen.getByRole('complementary', { name: 'Agent details' }));
  expect(panel.getAllByRole('heading').map((heading) => heading.textContent)).toEqual([
    'Details',
    'Sandbox machine',
    'Agent key scope',
    'Files',
    'Sharing',
    'Service access',
    'Skills',
  ]);
  const actions = [
    panel.getByRole('button', { name: 'Browse files' }),
    panel.getByRole('button', { name: 'Manage share links' }),
    panel.getByRole('link', { name: 'Manage on Sandbox' }),
    panel.getByRole('button', { name: 'Sandbox operation progress' }),
  ];
  for (const action of actions) {
    expect(action).toHaveClass('agent-details__link');
    expect(action).not.toHaveClass('button');
  }
  expect(panel.getByRole('button', { name: 'Manage share links' })).toBeEnabled();
  view.rerender(draw(false));
  expect(screen.getByRole('button', { name: 'Manage share links' })).toBeDisabled();
});
