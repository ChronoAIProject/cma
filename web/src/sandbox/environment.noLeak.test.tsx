import { ApiError } from '@cma/client';
import { fireEvent, getRoles, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { referenceClient } from '../test/references';
import {
  agent,
  fixture as sharedHierarchyFixture,
  sandbox,
  workspace,
  worktree,
} from '../resources/SharedHierarchy.fixture';
import { SandboxAccess, SandboxConnectedTools } from './SandboxAccess';
import { SandboxAlerts } from './SandboxAlerts';
import { SandboxPage } from './SandboxPage';

const sentinels = [
  'agent-0123456789abcdef0123456789abcdef',
  '0123456789abcdef0123456789abcdef',
  'chrono-llm-public',
  'ornn-api',
  'authority/key/body',
  'cma.agent.live_gap',
  'agent-events-v2',
  'Preference-Applied',
  'RAW_ERROR_SENTINEL',
];

it('keeps arbitrary provisioning failure fields out of the page', () => {
  const detail = 'The build runner replied with an unexpected value.';
  const remediation = 'Ask the host operator to inspect the original payload.';
  const { container } = render(
    <SandboxAlerts
      sandbox={{
        ...sandboxFixture('failed'),
        failure: { class: 'unexpected_failure', detail, remediation },
      }}
      heading={{ current: null }}
      pollError={false}
      stale={false}
    />,
  );
  expect(scan(container, detail)).toEqual([]);
  expect(scan(container, remediation)).toEqual([]);
  expect(screen.getByRole('alert')).toHaveTextContent(
    'Review the environment details for the next step.',
  );
});

it('shows service approval while a Sandbox key renewal is on hold', () => {
  render(
    <SandboxAlerts
      sandbox={{ ...sandboxFixture('active'), credentialRenewalRequiresApproval: true }}
      heading={{ current: null }}
      pollError={false}
      stale={false}
    />,
  );
  expect(screen.getByRole('alert')).toHaveTextContent(
    'CMA can no longer renew them for you. Approve the same tools again to keep them.',
  );
});

it('offers approval again for the original Agent when available', async () => {
  const run = vi.fn();
  const sandbox = {
    ...sandboxFixture('active'),
    credentialRenewalRequiresApproval: true,
    credentialRenewalExpiresAt: '2027-01-29T12:00:00Z',
  };
  render(
    <SandboxAlerts
      sandbox={sandbox}
      heading={{ current: null }}
      pollError={false}
      stale={false}
      approval={{ canSubmit: true, pending: false, error: false, run }}
    />,
  );
  expect(screen.getByRole('alert')).toHaveTextContent('This Sandbox will lose its tools on');
  await userEvent.click(screen.getByRole('button', { name: 'Approve again' }));
  expect(run).toHaveBeenCalledOnce();
});

function scan(root: HTMLElement, needle: string) {
  const kinds = new Set<string>();
  if (root.textContent?.includes(needle)) kinds.add('text');
  const queries = within(root);
  const contains = (value: string) => value.includes(needle);
  const encoded = encodeURIComponent(needle);
  for (const role of Object.keys(getRoles(root))) {
    if (queries.queryAllByRole(role, { hidden: true, name: contains }).length)
      kinds.add('accessible name');
    if (queries.queryAllByRole(role, { hidden: true, description: contains }).length)
      kinds.add('accessible description');
  }
  for (const element of root.querySelectorAll<HTMLElement>('*')) {
    for (const { name, value } of element.attributes) {
      if (contains(value) || (name === 'href' && value.includes(encoded))) kinds.add(name);
    }
    if ('value' in element && typeof element.value === 'string' && element.value.includes(needle))
      kinds.add('value');
  }
  return [...kinds];
}

it('uses safe labels for the shared Sandbox Workspace and its contents', async () => {
  const test = sharedHierarchyFixture();
  const original = test.fetch.getMockImplementation()!;
  const opaque = 'ac12ac12ac12ac12ac12ac12ac12ac12';
  test.fetch.mockImplementation(async (input) => {
    if (String(input).endsWith('/sandboxes/' + sandbox.id))
      return Response.json({ ...sandbox, workspaces: [{ ...workspace, name: opaque }] });
    if (String(input).endsWith('/workspaces/' + workspace.id))
      return Response.json({
        ...workspace,
        worktrees: [{ ...worktree, name: opaque }],
        agents: [{ ...agent, title: opaque }],
      });
    return original(input);
  });
  const { container } = test.show();
  const user = userEvent.setup();
  await user.click(await screen.findByRole('button', { name: 'Show Agents in Workspace' }));
  expect(await screen.findByRole('link', { name: 'Untitled agent' })).toHaveAttribute(
    'href',
    '/agents/agt_shared',
  );
  expect(screen.getByText('Worktree')).toBeVisible();
  expect(scan(container, opaque)).toEqual([]);
});

it('offers retry guidance without rendering the embedded Workspace read error', async () => {
  const test = sharedHierarchyFixture();
  const original = test.fetch.getMockImplementation()!;
  const diagnostic = 'The Workspace reader returned an unexpected value.';
  test.fetch.mockImplementation(async (input) =>
    String(input).endsWith('/workspaces/' + workspace.id)
      ? Response.json({ code: 'unavailable', detail: diagnostic }, { status: 503 })
      : original(input),
  );
  const { container } = test.show();
  const user = userEvent.setup();
  await user.click(await screen.findByRole('button', { name: `Show Agents in ${workspace.name}` }));
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'Check Workspace access and try again.',
  );
  expect(scan(container, diagnostic)).toEqual([]);
  expect(screen.getByRole('button', { name: 'Check Workspace access' })).toBeEnabled();
});

it('keeps malformed commit data out of the Machine repository disclosure', async () => {
  const opaqueId = '0123456789abcdef0123456789abcdef';
  const diagnostic = 'The repository resolver returned an unexpected value.';
  const { container } = render(
    <SandboxPage
      client={agentClient({
        readWorkspace: async () => ({
          ...workspaceFixture(),
          source: {
            type: 'repository_snapshot',
            url: 'https://example.test/source.git',
            source_commit: opaqueId,
          },
          resolvedCommit: diagnostic,
        }),
      })}
      sandboxId="sbx_1"
      revision={0}
      permissions={{
        createWorkspace: false,
        createAgent: false,
        pauseSandbox: false,
        deleteSandbox: false,
        removeWorkspace: false,
        stopAgent: false,
        deleteAgent: false,
        exportHistory: false,
      }}
      busy={false}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );
  fireEvent.click(await screen.findByRole('tab', { name: 'Machine' }));
  const disclosure = await screen.findByText('Repository details');
  expect(scan(container, opaqueId)).toEqual([]);
  expect(scan(container, diagnostic)).toEqual([]);
  fireEvent.click(disclosure);
  expect(screen.getByText('https://example.test/source.git')).toBeVisible();
  expect(screen.getAllByText('Version unavailable')).toHaveLength(2);
  expect(scan(container, opaqueId)).toEqual([]);
  expect(scan(container, diagnostic)).toEqual([]);
});

it.each(sentinels)('detects unsafe values in inspected DOM sinks (%#)', (value) => {
  const { container } = render(
    <>
      <span hidden id="environment-test-description">
        {value}
      </span>
      <img alt={value} />
      <a href={`https://catalog.example.test/services/${encodeURIComponent(value)}`}>Tool</a>
      <input
        aria-label={value}
        aria-describedby="environment-test-description"
        title={value}
        placeholder={value}
        defaultValue={value}
        data-test-value={value}
      />
    </>,
  );
  expect(scan(container, value)).toEqual(
    expect.arrayContaining([
      'text',
      'accessible name',
      'accessible description',
      'aria-label',
      'alt',
      'href',
      'title',
      'placeholder',
      'value',
      'data-test-value',
    ]),
  );
});

it.each(sentinels)(
  'keeps untrusted Environment and Machine facts out of the DOM (%#)',
  async (value) => {
    const sandboxId = /^[a-f0-9]{32}$/.test(value) ? value : 'sbx_1';
    const { container } = render(
      <SandboxPage
        client={agentClient({
          readSandbox: async () => ({
            ...sandboxFixture('failed'),
            id: sandboxId,
            name: value,
            ownerName: value,
            runtimeVersion: value,
            failure: { class: 'terminal_validation', detail: value, remediation: value },
          }),
        })}
        sandboxId={sandboxId}
        revision={0}
        permissions={{
          createWorkspace: false,
          createAgent: false,
          pauseSandbox: false,
          deleteSandbox: false,
          removeWorkspace: false,
          stopAgent: false,
          deleteAgent: false,
          exportHistory: false,
        }}
        busy={false}
        onAction={vi.fn()}
        onNavigate={vi.fn()}
      />,
    );
    expect(await screen.findByRole('heading', { name: 'Environment' })).toBeVisible();
    expect(scan(container, value)).toEqual([]);
    fireEvent.click(screen.getByRole('tab', { name: 'Machine' }));
    const owner = screen.getByText('Name unavailable');
    expect(owner).not.toBeVisible();
    expect(scan(container, value)).toEqual([]);
    fireEvent.click(screen.getByText('Machine details', { selector: 'summary' }));
    expect(owner).toBeVisible();
    expect(scan(container, value)).toEqual([]);
  },
);

it.each(sentinels)(
  'keeps unsafe catalogue and skill fields out of owner controls (%#)',
  async (value) => {
    const user = userEvent.setup();
    const profiles = referenceClient();
    const services = [
      {
        id: 'fixture-tool',
        name: value,
        description: value,
        catalogId: 'fixture-catalogue',
        detailUrl: `https://catalog.example.test/services/${encodeURIComponent(value)}`,
      },
      {
        id: 'visible-tool',
        name: 'Fixture tool',
        catalogId: 'visible-catalogue',
        detailUrl: 'https://catalog.example.test/services/fixture',
      },
    ];
    const searchSkills = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(503, value, 'profile_skills_unavailable', value))
      .mockResolvedValue({
        items: [
          { id: 'fixture-skill', name: value, description: value, versions: [value, '1.2'] },
          { id: 'next-skill', name: 'Fixture skill', versions: ['2.0'] },
        ],
      });
    const install = vi.fn().mockRejectedValue(new Error(`Installer response: ${value}`));
    const client = agentClient({
      installAgentSkill: install,
      readAgentSkills: async () => ({
        items: [
          { id: 'fixture-skill', name: value, version: value, source: 'ornn', status: 'installed' },
        ],
        can_install: true,
        pending: false,
      }),
    });
    render(
      <CmaClientProvider
        client={client}
        profiles={{
          ...profiles,
          authoring: { ...profiles.authoring!, listServices: async () => services, searchSkills },
        }}
      >
        <section aria-label="Tool summary">
          <SandboxConnectedTools active tools={['fixture-tool', 'visible-tool']} />
        </section>
        <SandboxAccess
          sandbox={sandboxFixture()}
          contents={{
            workspaces: [workspaceFixture()],
            agents: [{ ...AGENT_DETAIL, status: 'ready' }],
            failed: false,
          }}
          owner="owner"
          active
          onRetry={vi.fn()}
        />
      </CmaClientProvider>,
    );
    const summary = within(screen.getByRole('region', { name: 'Tool summary' }));
    const catalogueLink = await summary.findByRole('link', { name: 'Fixture tool' });
    expect(catalogueLink).toBeVisible();
    expect(catalogueLink.querySelector('svg')).toBeNull();
    expect(summary.getByText('Tool unavailable')).toBeVisible();
    expect(scan(document.body, value)).toEqual([]);
    await user.click(screen.getByRole('button', { name: 'Add tool' }));
    const tools = within(screen.getByRole('dialog', { name: 'Add tools' }));
    expect(await tools.findByRole('checkbox', { name: 'Tool unavailable' })).toBeEnabled();
    expect(scan(document.body, value)).toEqual([]);
    await user.click(tools.getByRole('button', { name: 'Cancel' }));

    const addSkill = await screen.findByRole('button', { name: /^Add skill to / });
    await waitFor(() => expect(addSkill).toBeEnabled());
    await user.click(addSkill);
    const skills = within(screen.getByRole('dialog', { name: /^Add skill to / }));
    expect(await skills.findByText('The skills catalogue is unavailable.')).toBeVisible();
    expect(scan(document.body, value)).toEqual([]);
    await user.click(skills.getByRole('button', { name: 'Retry Ornn catalog' }));
    expect(await skills.findByRole('button', { name: 'Install Skill' })).toBeDisabled();
    expect(skills.getByText('Version unavailable', { selector: 'span' })).toBeVisible();
    expect(scan(document.body, value)).toEqual([]);

    await user.click(skills.getByRole('button', { name: 'Install Fixture skill' }));
    await screen.findByText('Installation could not be confirmed. Retry the same request.');
    expect(scan(document.body, value)).toEqual([]);
    expect(scan(document.body, 'Installer response:')).toEqual([]);
    await user.click(skills.getByRole('button', { name: 'Close' }));
    await user.click(await screen.findByRole('button', { name: 'Retry installation' }));
    await waitFor(() => expect(install).toHaveBeenCalledTimes(2));
    expect(
      install.mock.calls[0]?.[2].idempotencyKey === install.mock.calls[1]?.[2].idempotencyKey,
    ).toBe(true);
  },
);
