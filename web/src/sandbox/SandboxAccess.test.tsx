import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import type { AgentDetail } from '../api/types';
import { accessRequests } from '../agent/accessRequests';
import { saveScopeUpdate } from '../agent/scopeUpdateStorage';
import { connectionClient } from '../connections/client';
import type { SandboxContents } from '../resources/retainedOwnerViews';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { referenceClient } from '../test/references';
import { SandboxAccess } from './SandboxAccess';

const baseline = ['chrono-llm-public', 'ornn-api'];
const second: AgentDetail = {
  ...AGENT_DETAIL,
  id: 'agt_2',
  worktree: { ...AGENT_DETAIL.worktree, id: 'wkt_2', agentId: 'agt_2' },
};

beforeEach(() => {
  sessionStorage.clear();
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'owner',
    ready: true,
    checked_at: '2026-10-21T00:00:00Z',
    services: [],
  });
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
});
afterEach(() => {
  vi.restoreAllMocks();
});

function show(
  contents: SandboxContents | undefined,
  { notOwner = false, onRetry = vi.fn() }: { notOwner?: boolean; onRetry?: () => void } = {},
) {
  return render(
    <CmaClientProvider client={agentClient()} profiles={referenceClient()}>
      <SandboxAccess
        sandbox={{ ...sandboxFixture(), nyxidServices: [...baseline, 'github'] }}
        contents={contents}
        owner={notOwner ? undefined : 'owner'}
        active
        onRetry={onRetry}
      />
    </CmaClientProvider>,
  );
}

it('edits the Sandbox-wide scope with the required services locked and saves through an Agent', async () => {
  const replace = vi.spyOn(accessRequests, 'replace').mockResolvedValue({
    id: 'access-1',
    agent_id: 'agt_1',
    status: 'applying',
    services: baseline,
    reason: 'Owner revised scope.',
  });
  show({
    workspaces: [workspaceFixture()],
    agents: [{ ...AGENT_DETAIL, reach: [...baseline, 'storage'] }],
    failed: false,
  });
  await userEvent.click(screen.getByText('Add or remove tools'));
  expect(screen.getByRole('group', { name: 'Agent key scope' })).toBeVisible();
  expect(
    screen.getByText('These services are shared by all Agents in this Sandbox.'),
  ).toBeVisible();
  for (const scope of baseline) {
    expect(screen.getByRole('checkbox', { name: `${scope} Required` })).toBeChecked();
    expect(screen.getByRole('checkbox', { name: `${scope} Required` })).toBeDisabled();
  }
  await userEvent.click(await screen.findByRole('checkbox', { name: 'Chrono Storage' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Save scope' })).toBeEnabled());
  await userEvent.click(screen.getByRole('button', { name: 'Save scope' }));
  await screen.findByText('Updating the key and notifying your Agent…');
  expect(replace).toHaveBeenCalledWith(
    'agt_1',
    baseline,
    [...baseline, 'storage'],
    expect.any(String),
    expect.any(AbortSignal),
  );
});

it('matches the same Sandbox services with or without surrounding search whitespace', async () => {
  show({ workspaces: [workspaceFixture()], agents: [AGENT_DETAIL], failed: false });
  await userEvent.click(screen.getByText('Add or remove tools'));
  await screen.findByRole('checkbox', { name: 'GitHub' });

  const search = screen.getByRole('textbox', { name: 'Search services' });
  const services = within(screen.getByRole('list', { name: 'Services' }));
  for (const name of ['GitHub', 'Chrono Storage']) {
    for (const query of [name, ` ${name}`, `${name} `]) {
      fireEvent.change(search, { target: { value: query } });
      expect(services.getByRole('checkbox', { name })).toBeVisible();
      expect(screen.getByRole('status')).toHaveTextContent('1 service matches your search');
      expect(services.getByRole('checkbox', { name: 'GitHub' })).toBeChecked();
    }
  }
  fireEvent.change(search, { target: { value: 'no matching service' } });
  expect(screen.getByText('No services match your search.')).toBeVisible();
  expect(services.queryByRole('checkbox', { name: 'Chrono Storage' })).not.toBeInTheDocument();
  expect(services.getByRole('checkbox', { name: 'GitHub' })).toBeChecked();
  expect(services.getByRole('checkbox', { name: 'ornn-api Required' })).toBeChecked();
});

it('continues a retained scope update through the Agent that holds it', async () => {
  saveScopeUpdate('owner', 'agt_2', {
    key: 'retained-key',
    services: baseline,
    expectedServices: [...baseline, 'github'],
  });
  show({ workspaces: [workspaceFixture()], agents: [AGENT_DETAIL, second], failed: false });
  expect(await screen.findByRole('button', { name: 'Retry scope update' })).toBeEnabled();
});

it('prefers a running Agent when none holds an update', async () => {
  const replace = vi.spyOn(accessRequests, 'replace').mockRejectedValue(new Error('Refused.'));
  show({
    workspaces: [workspaceFixture()],
    agents: [
      { ...AGENT_DETAIL, status: 'stopped', reach: [...baseline, 'storage'] },
      { ...second, reach: [...baseline, 'storage'] },
    ],
    failed: false,
  });
  await userEvent.click(await screen.findByRole('checkbox', { name: 'Chrono Storage' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Save scope' })).toBeEnabled());
  await userEvent.click(screen.getByRole('button', { name: 'Save scope' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Refused.');
  expect(replace.mock.calls[0]?.[0]).toBe('agt_2');
});

it('lists effective access read-only and says how to enable changes without an Agent', () => {
  show({ workspaces: [{ ...workspaceFixture(), agents: [] }], agents: [], failed: false });
  expect(screen.queryByRole('group', { name: 'Agent key scope' })).not.toBeInTheDocument();
  expect(screen.getByText('Authorized tools')).toBeInTheDocument();
  expect(
    screen.getByText('Tool access can be changed once this environment has a task.'),
  ).toBeInTheDocument();
});

it('offers a retry when the Agents could not be read', async () => {
  const onRetry = vi.fn();
  show({ workspaces: [workspaceFixture()], agents: [], failed: true }, { onRetry });
  expect(screen.getByText(/Service access could not be loaded/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
  expect(onRetry).toHaveBeenCalledOnce();
});

it('waits quietly while Agents are still being read, and offers no editor to a non-owner', () => {
  const view = show({ workspaces: [workspaceFixture()], agents: [], failed: false });
  expect(screen.queryByText(/Service access can be changed/)).not.toBeInTheDocument();
  expect(screen.queryByText(/could not be loaded/)).not.toBeInTheDocument();
  view.unmount();
  show(
    { workspaces: [workspaceFixture()], agents: [AGENT_DETAIL], failed: false },
    { notOwner: true },
  );
  expect(screen.queryByRole('group', { name: 'Agent key scope' })).not.toBeInTheDocument();
  expect(screen.getByText('Authorized tools')).toBeInTheDocument();
});

it('keeps scope controls constrained to narrow containers while preserving paused Sandbox scope editing', async () => {
  const replace = vi.spyOn(accessRequests, 'replace').mockResolvedValue({
    id: 'access-paused',
    agent_id: 'agt_1',
    status: 'applying',
    services: [...baseline, 'github'],
    reason: 'Owner revised scope.',
  });
  show({
    workspaces: [workspaceFixture()],
    agents: [
      {
        ...AGENT_DETAIL,
        status: 'paused',
        sandbox: { ...AGENT_DETAIL.sandbox, status: 'paused' },
        reach: baseline,
      },
    ],
    failed: false,
  });
  await userEvent.click(screen.getByText('Add or remove tools'));
  expect(
    screen.getByText('The Sandbox is paused. Saved access will be applied when you resume it.'),
  ).toBeVisible();
  await screen.findByText('Search to find services.');
  await userEvent.type(screen.getByRole('textbox', { name: 'Search services' }), 'GitHub');
  await userEvent.click(await screen.findByRole('checkbox', { name: 'GitHub' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Save scope' })).toBeEnabled());
  await userEvent.click(screen.getByRole('button', { name: 'Save scope' }));
  expect(replace).toHaveBeenCalledWith(
    'agt_1',
    [...baseline, 'github'],
    baseline,
    expect.any(String),
    expect.any(AbortSignal),
  );

  const settingsCss = readFileSync(resolve(process.cwd(), 'src/agent/Settings.css'), 'utf8');
  expect(settingsCss).toMatch(/\.agent-settings\s*\{[^}]*min-width: 0[^}]*overflow-wrap: anywhere/);
  expect(settingsCss).toMatch(
    /\.agent-settings-scopes\s*\{[^}]*grid-template-columns: minmax\(0, 1fr\)[^}]*min-width: 0[^}]*min-inline-size: 0/,
  );
  const sandboxCss = readFileSync(resolve(process.cwd(), 'src/sandbox/SandboxPage.css'), 'utf8');
  expect(sandboxCss).toMatch(/\.sandbox-page__band\s*\{[^}]*min-width: 0/);
  expect(sandboxCss).toMatch(/\.sandbox-page \[data-scope-editor\]\s*\{[^}]*min-width: 0/);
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
      <CmaClientProvider client={agentClient()} profiles={referenceClient()}>
        <SandboxAccess
          sandbox={{ ...sandboxFixture(), nyxidServices: [...baseline, 'api-github'] }}
          contents={{
            workspaces: [workspaceFixture()],
            agents: [{ ...AGENT_DETAIL, reach: ['api-github'] }],
            failed: false,
          }}
          owner="owner"
          active
          onRetry={vi.fn()}
        />
      </CmaClientProvider>,
    );
    expect(screen.queryByRole('region', { name: 'GitHub connections' })).not.toBeInTheDocument();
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
