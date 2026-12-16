import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import type { AgentDetail, SandboxDetail } from '../api/types';
import { accessRequests } from '../agent/accessRequests';
import { saveScopeUpdate } from '../agent/scopeUpdateStorage';
import { connectionClient } from '../connections/client';
import { deferred } from '../data/testing/deferred.test-support';
import type { SandboxContents } from '../resources/retainedOwnerViews';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { referenceClient } from '../test/references';
import { SandboxAccess, SandboxConnectedTools } from './SandboxAccess';
import { optionalSandboxServices } from './environmentDisplay';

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

it('falls back to tool access from a current Agent when the Sandbox has no tool projection', () => {
  const sandbox = { ...sandboxFixture(), nyxidServices: undefined };
  const deleted: AgentDetail = {
    ...AGENT_DETAIL,
    status: 'deleted',
    reach: [...baseline, 'storage'],
  };
  const active = { ...second, reach: [...baseline, 'github'] };
  const contents = { agents: [deleted, active], workspaces: [], failed: false };

  expect(optionalSandboxServices(sandbox, contents)).toEqual(['github']);
  expect(optionalSandboxServices(sandbox, { ...contents, agents: [deleted] })).toBeUndefined();
  expect(optionalSandboxServices({ ...sandbox, nyxidServices: [] }, contents)).toEqual([]);
});

it('subscribes to the tool catalogue only while the summary is active', async () => {
  const read = vi.fn((options?: { signal?: AbortSignal }) => {
    const signal = options?.signal;
    return new Promise<never>((_, reject) => {
      signal?.addEventListener('abort', () => reject(signal.reason), { once: true });
    });
  });
  const client = agentClient();
  const reference = referenceClient();
  const profiles = { ...reference, authoring: { ...reference.authoring!, listServices: read } };
  const view = (active: boolean) => (
    <CmaClientProvider client={client} profiles={profiles}>
      <SandboxConnectedTools active={active} tools={['github']} />
    </CmaClientProvider>
  );
  const { rerender } = render(view(false));
  expect(read).not.toHaveBeenCalled();
  rerender(view(true));
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  const signal = read.mock.calls[0]?.[0]?.signal;
  rerender(view(false));
  await waitFor(() => expect(signal?.aborted).toBe(true));
});

function show(
  contents: SandboxContents | undefined,
  {
    notOwner = false,
    onRetry = vi.fn(),
    sandbox = sandboxFixture(),
  }: { notOwner?: boolean; onRetry?: () => void; sandbox?: SandboxDetail } = {},
) {
  return render(
    <CmaClientProvider client={agentClient()} profiles={referenceClient()}>
      <SandboxAccess
        sandbox={sandbox}
        contents={contents}
        owner={notOwner ? undefined : 'owner'}
        active
        onRetry={onRetry}
      />
    </CmaClientProvider>,
  );
}

it.each([
  { failed: false, notOwner: false, title: 'No task skills to show' },
  { failed: true, notOwner: false, title: 'Installed skills not reported' },
  { failed: false, notOwner: true, title: 'Installed skills not reported' },
])(
  'displays "$title" for empty children (failed $failed, read-only $notOwner)',
  ({ failed, notOwner, title }) => {
    const sandbox = { ...sandboxFixture(), workspaces: [], workspaceCount: 0 };
    show({ workspaces: [], agents: [], failed }, { notOwner, sandbox });
    const skills = within(screen.getByRole('region', { name: 'Skills by workspace' }));
    expect(skills.getByText(title, { exact: true })).toBeVisible();
    if (failed || notOwner) {
      expect(skills.queryByText('No task skills to show')).toBeNull();
      expect(
        skills.getByText('The current list of installed skills is unavailable.'),
      ).toBeVisible();
    }
  },
);

it('reserves a loading card while workspace tasks have no detailed observations', () => {
  show({ workspaces: [workspaceFixture()], agents: [], failed: false });
  const skills = within(screen.getByRole('region', { name: 'Skills by workspace' }));
  expect(skills.getByRole('status', { name: 'Loading skills' })).toBeVisible();
  expect(skills.queryByText('No task skills to show')).toBeNull();
});

it('uses refreshed Sandbox grants while keeping an unsaved removal', async () => {
  const client = agentClient();
  const profiles = referenceClient();
  const contents = {
    workspaces: [workspaceFixture()],
    agents: [{ ...AGENT_DETAIL, reach: [...baseline, 'storage'] }],
    failed: false,
  };
  const view = (nyxidServices: readonly string[]) => (
    <CmaClientProvider client={client} profiles={profiles}>
      <SandboxAccess
        sandbox={{ ...sandboxFixture(), nyxidServices }}
        contents={contents}
        owner="owner"
        active
        onRetry={() => {}}
      />
    </CmaClientProvider>
  );
  const { rerender } = render(view(['storage']));
  await userEvent.click(await screen.findByRole('button', { name: 'Remove Chrono Storage' }));
  const dialog = within(screen.getByRole('dialog', { name: 'Add tools' }));
  expect(await dialog.findByText('Pending removal')).toBeVisible();
  rerender(view(['storage', 'github']));
  expect(await dialog.findByRole('checkbox', { name: 'GitHub' })).toBeChecked();
  expect(dialog.getByText('Pending removal')).toBeVisible();
  await userEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
  expect(screen.getByRole('button', { name: 'Remove GitHub' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Remove Chrono Storage' })).toBeVisible();
});

it('restores focus after cancelling or completing a tool removal', async () => {
  const user = userEvent.setup();
  vi.spyOn(accessRequests, 'replace').mockResolvedValue({
    id: 'access-1',
    agent_id: 'agt_1',
    status: 'succeeded',
    services: baseline,
    reason: 'Owner revised scope.',
  });
  show({
    workspaces: [workspaceFixture()],
    agents: [{ ...AGENT_DETAIL, reach: [...baseline, 'storage'] }],
    failed: false,
  });
  const remove = await screen.findByRole('button', { name: 'Remove Chrono Storage' });
  await user.click(remove);
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  await waitFor(() => expect(remove).toHaveFocus());
  await user.click(remove);
  const save = screen.getByRole('button', { name: 'Save tools' });
  await waitFor(() => expect(save).toBeEnabled());
  await user.click(save);
  await waitFor(() => expect(screen.getByRole('button', { name: 'Add tool' })).toHaveFocus());
  expect(remove).not.toBeInTheDocument();
});

it('edits the Sandbox-wide scope with the required services locked and saves through an Agent', async () => {
  const submission = deferred<Awaited<ReturnType<typeof accessRequests.replace>>>();
  const replace = vi.spyOn(accessRequests, 'replace').mockReturnValue(submission.promise);
  show({
    workspaces: [workspaceFixture()],
    agents: [{ ...AGENT_DETAIL, reach: [...baseline, 'storage'] }],
    failed: false,
  });
  expect(screen.getByRole('heading', { name: 'Connected tools' })).toBeVisible();
  expect(screen.getByText('Access granted')).toBeVisible();
  for (const scope of baseline)
    expect(screen.queryByText(scope, { exact: true })).not.toBeInTheDocument();
  await userEvent.click(await screen.findByRole('button', { name: 'Remove Chrono Storage' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Save tools' })).toBeEnabled());
  await userEvent.click(screen.getByRole('button', { name: 'Save tools' }));
  const saving = await screen.findByRole('button', { name: 'Saving tools…' });
  expect(saving).toBeDisabled();
  expect(saving).toHaveAttribute('data-visible-pending', 'true');
  submission.resolve({
    id: 'access-1',
    agent_id: 'agt_1',
    status: 'applying',
    services: baseline,
    reason: 'Owner revised scope.',
  });
  await screen.findByText('Updating tool access…');
  expect(screen.getByRole('button', { name: 'Save tools' })).not.toHaveAttribute(
    'data-visible-pending',
  );
  expect(replace).toHaveBeenCalledWith(
    'agt_1',
    baseline,
    [...baseline, 'storage'],
    expect.any(String),
    expect.any(AbortSignal),
  );
});

it('matches the same Sandbox services with or without surrounding search whitespace', async () => {
  show({
    workspaces: [workspaceFixture()],
    agents: [{ ...AGENT_DETAIL, reach: [...baseline, 'github'] }],
    failed: false,
  });
  await userEvent.click(screen.getByRole('button', { name: 'Add tool' }));
  const search = screen.getByRole('textbox', { name: 'Find a tool' });
  await screen.findByRole('checkbox', { name: 'Chrono Storage' });
  const available = within(screen.getByRole('list', { name: 'Services' }));
  for (const query of ['Chrono Storage', ' Chrono Storage', 'Chrono Storage ']) {
    fireEvent.change(search, { target: { value: query } });
    expect(available.getByRole('checkbox', { name: 'Chrono Storage' })).toBeVisible();
    expect(available.getByRole('checkbox', { name: 'GitHub' })).toBeChecked();
  }
  fireEvent.change(search, { target: { value: 'no matching service' } });
  expect(screen.getByText('No services match your search.')).toBeVisible();
  expect(available.queryByRole('checkbox', { name: 'Chrono Storage' })).not.toBeInTheDocument();
  expect(available.getByRole('checkbox', { name: 'GitHub' })).toBeChecked();
});

it('offers the correct preflight action as tool connections are checked again', async () => {
  const user = userEvent.setup();
  const check = vi
    .mocked(connectionClient.check)
    .mockRejectedValueOnce(new Error('Fixture connection check failed'))
    .mockResolvedValueOnce({
      owner: 'owner',
      ready: false,
      checked_at: '2026-10-21T00:00:00Z',
      services: [],
    });
  show({
    workspaces: [workspaceFixture()],
    agents: [{ ...AGENT_DETAIL, reach: [...baseline, 'storage'] }],
    failed: false,
  });
  await user.click(await screen.findByRole('button', { name: 'Remove Chrono Storage' }));
  const dialog = within(screen.getByRole('dialog', { name: 'Add tools' }));
  const retry = await dialog.findByRole('button', { name: 'Retry connection check' });
  expect(dialog.queryByRole('button', { name: 'Connect services before saving' })).toBeNull();
  await user.click(retry);
  const recheck = await dialog.findByRole('button', { name: 'Check connections again' });
  expect(dialog.getByRole('button', { name: 'Connect services before saving' })).toBeEnabled();
  expect(dialog.queryByRole('button', { name: 'Retry connection check' })).toBeNull();
  await user.click(recheck);
  await waitFor(() => expect(dialog.getByRole('button', { name: 'Save tools' })).toBeEnabled());
  expect(check).toHaveBeenCalledTimes(3);
});

it('continues a retained scope update through the Agent that holds it', async () => {
  saveScopeUpdate('owner', 'agt_2', {
    key: 'retained-key',
    services: baseline,
    expectedServices: [...baseline, 'github'],
  });
  show({ workspaces: [workspaceFixture()], agents: [AGENT_DETAIL, second], failed: false });
  expect(await screen.findByRole('button', { name: 'Retry tool update' })).toBeEnabled();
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
  await userEvent.click(await screen.findByRole('button', { name: 'Remove Chrono Storage' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Save tools' })).toBeEnabled());
  await userEvent.click(screen.getByRole('button', { name: 'Save tools' }));
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'We couldn’t confirm the tool access change. Check its status again.',
  );
  expect(replace.mock.calls[0]?.[0]).toBe('agt_2');
});

it('lists effective access read-only and says how to enable changes without an Agent', async () => {
  show(
    { workspaces: [{ ...workspaceFixture(), agents: [] }], agents: [], failed: false },
    { sandbox: { ...sandboxFixture(), nyxidServices: ['github'] } },
  );
  expect(screen.queryByRole('button', { name: 'Add tool' })).not.toBeInTheDocument();
  const list = screen.getByRole('list', { name: 'Connected tools' });
  const tools = within(list);
  const link = await tools.findByRole('link', { name: 'GitHub' });
  expect(link).toBeVisible();
  expect(link).toHaveAttribute('rel', 'noopener noreferrer');
  expect(list.querySelectorAll('svg')).toHaveLength(1);
  expect(tools.getByText('Access granted')).toBeVisible();
  expect(tools.queryByRole('button')).not.toBeInTheDocument();
  expect(
    screen.getByText('Tool access can be changed once this environment has a task.'),
  ).toBeInTheDocument();
});

it('offers a retry when the Agents could not be read', async () => {
  const onRetry = vi.fn();
  show(
    { workspaces: [workspaceFixture()], agents: [], failed: true },
    { onRetry, sandbox: { ...sandboxFixture(), nyxidServices: ['github'] } },
  );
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
  expect(screen.queryByRole('button', { name: 'Add tool' })).not.toBeInTheDocument();
  const tools = within(screen.getByRole('list', { name: 'Connected tools' }));
  expect(tools.getByText('Access granted')).toBeVisible();
  expect(tools.queryByRole('button')).not.toBeInTheDocument();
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
  await userEvent.click(screen.getByRole('button', { name: 'Add tool' }));
  expect(
    screen.getByText('The Sandbox is paused. Saved access will be applied when you resume it.'),
  ).toBeVisible();
  await userEvent.type(screen.getByRole('textbox', { name: 'Find a tool' }), 'GitHub');
  await userEvent.click(await screen.findByRole('checkbox', { name: 'GitHub' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Save tools' })).toBeEnabled());
  await userEvent.click(screen.getByRole('button', { name: 'Save tools' }));
  expect(replace).toHaveBeenCalledWith(
    'agt_1',
    [...baseline, 'github'],
    baseline,
    expect.any(String),
    expect.any(AbortSignal),
  );

  const settingsCss = readFileSync(
    resolve(process.cwd(), 'src/agent/ScopePicker.module.css'),
    'utf8',
  );
  expect(settingsCss).toMatch(
    /\.toolPicker\s*\{[^}]*grid-template-columns: minmax\(0, 1fr\)[^}]*min-width: 0[^}]*min-inline-size: 0/,
  );
  const sandboxCss = readFileSync(
    resolve(process.cwd(), 'src/sandbox/SandboxPage.module.css'),
    'utf8',
  );
  expect(sandboxCss).toMatch(/\.providerGrid > li\s*\{[^}]*min-width: 0/);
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
