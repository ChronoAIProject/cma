import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { createClient } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { SandboxDetail } from '../api/types';
import type { TreePermissions } from '../shell/Tree';
import { agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { NamedReferences } from '../test/references';
import { SandboxPage } from './SandboxPage';

const permissions: TreePermissions = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: true,
  deleteSandbox: true,
  removeWorkspace: true,
  stopAgent: true,
  deleteAgent: true,
  exportHistory: true,
};

function openMoreActions() {
  fireEvent.click(screen.getByRole('button', { name: 'More actions' }));
}

/** A More actions row; its accessible name also carries any unavailable reason. */
function menuItem(name: string) {
  return screen.getByRole('menuitem', { name: new RegExp(`^${name}`) });
}

// The page keeps its tab in the address.
beforeEach(() => window.history.replaceState(null, '', '/sandboxes/sbx_1'));
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function lifecyclePage(readSandbox: () => Promise<SandboxDetail>) {
  return render(
    <SandboxPage
      client={agentClient({ readSandbox })}
      sandboxId="sbx_1"
      revision={0}
      permissions={{ ...permissions, createWorkspace: true, createAgent: true }}
      busy={false}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );
}

const savingSandbox = (): SandboxDetail => ({
  ...sandboxFixture(),
  lifecycle: {
    pause: { allowed: false, reason: 'checkpoint_in_progress' },
    revive: { allowed: false, reason: 'not_paused' },
  },
});

it('explains provider persistence while workspace, pause and delete actions remain usable', async () => {
  lifecyclePage(async () => sandboxFixture());
  fireEvent.click(await screen.findByRole('tab', { name: 'Machine' }));
  expect(
    await screen.findByText(/Files and installed software are saved with this environment/),
  ).toBeInTheDocument();
  expect(screen.queryByText(/S3 transfers/)).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Pause' })).toBeEnabled();
  openMoreActions();
  expect(menuItem('New workspace')).not.toHaveAttribute('aria-disabled', 'true');
  expect(menuItem('Delete Sandbox')).not.toHaveAttribute('aria-disabled', 'true');
  expect(screen.queryByText('Profile')).not.toBeInTheDocument();
  expect(screen.queryByText('Profile:')).not.toBeInTheDocument();
  expect(document.querySelector('a[href^="/profiles/"]')).toBeNull();
});

it.each(['active', 'paused'] as const)(
  'shows the creator name on the %s Sandbox page without opening Advanced',
  async (status) => {
    lifecyclePage(async () => ({
      ...sandboxFixture(),
      status,
      owner: 'creator-private-subject',
      ownerName: 'Sam Lee',
    }));
    fireEvent.click(await screen.findByRole('tab', { name: 'Machine' }));
    const owner = await screen.findByText('Owner');
    expect(owner.parentElement?.querySelector('dd')).toHaveTextContent('Sam Lee');
    expect(screen.queryByText('creator-private-subject')).not.toBeInTheDocument();
  },
);

it('does not replace a missing creator name with their subject ID', async () => {
  lifecyclePage(async () => ({ ...sandboxFixture(), owner: 'creator-private-subject' }));
  fireEvent.click(await screen.findByRole('tab', { name: 'Machine' }));
  expect(await screen.findByText('Name unavailable')).toBeInTheDocument();
  expect(screen.queryByText('creator-private-subject')).not.toBeInTheDocument();
});

it.each(['https://catalog.example.test', 'https://second.example.test'])(
  'links a paused Sandbox’s services through %s without relying on Agent reads',
  async (catalogOrigin) => {
    render(
      <NamedReferences catalogOrigin={catalogOrigin}>
        <SandboxPage
          client={agentClient({
            readSandbox: async () => ({
              ...sandboxFixture('paused'),
              nyxidServices: ['github', 'storage'],
              workspaces: [],
            }),
            readAgent: async () => {
              throw new Error('Agent unavailable');
            },
          })}
          sandboxId="sbx_1"
          revision={0}
          permissions={permissions}
          busy={false}
          onAction={vi.fn()}
          onNavigate={vi.fn()}
        />
      </NamedReferences>,
    );
    fireEvent.click(await screen.findByRole('tab', { name: 'Tools & Skills' }));
    expect(await screen.findByRole('link', { name: 'Chrono Storage' })).toHaveAttribute(
      'href',
      `${catalogOrigin}/services/catalog-storage`,
    );
    expect(screen.getByRole('link', { name: 'GitHub' })).toHaveAttribute(
      'href',
      `${catalogOrigin}/services/catalog-github`,
    );
    expect(screen.queryByText('Connected tools not reported')).not.toBeInTheDocument();
    expect(screen.queryByText('Requested services')).not.toBeInTheDocument();
  },
);

it('explains persistent PV storage in Technical details and exposes no snapshot controls', async () => {
  const sandbox = savingSandbox();
  lifecyclePage(async () => ({
    ...sandbox,
    lifecycle: sandbox.lifecycle,
  }));
  await act(async () => {});
  expect(screen.queryByText('Latest snapshot')).not.toBeInTheDocument();
  openMoreActions();
  await act(async () => fireEvent.click(menuItem('Machine details')));
  const machine = screen.getByRole('tabpanel', { name: 'Machine' });
  expect(machine).toBeVisible();
  fireEvent.click(within(machine).getByText('Machine details', { selector: 'summary' }));
  expect(within(machine).getByText('Saved files')).toBeVisible();
  expect(
    within(screen.getByRole('tabpanel', { name: 'Machine' })).getByText(
      /Files and installed software are saved with this environment/,
    ),
  ).toBeInTheDocument();
  expect(screen.queryByRole('link', { name: 'Download snapshot' })).not.toBeInTheDocument();
});

it('refreshes save eligibility and restores Pause only after the server clears it', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0.5);
  const readSandbox = vi
    .fn()
    .mockResolvedValueOnce(sandboxFixture())
    .mockResolvedValueOnce(savingSandbox())
    .mockResolvedValueOnce(savingSandbox())
    .mockResolvedValue(sandboxFixture());
  lifecyclePage(readSandbox);
  await act(async () => {});
  expect(screen.getByRole('button', { name: 'Pause' })).toBeEnabled();
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(
    screen.getByText('Running', { selector: '[role="status"] .badge__word' }),
  ).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Pause' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Pause' })).toHaveAccessibleDescription(
    /Progress is being saved/,
  );
  expect(screen.queryByText(/Saving started/)).not.toBeInTheDocument();
  openMoreActions();
  await act(async () => fireEvent.click(menuItem('Machine details')));
  fireEvent.click(screen.getByText('Machine details', { selector: 'summary' }));
  expect(
    within(screen.getByRole('tabpanel', { name: 'Machine' })).getByText(
      /Files and installed software are saved with this environment/,
    ),
  ).toBeInTheDocument();
  fireEvent.click(screen.getByRole('tab', { name: 'Overview' }));
  openMoreActions();
  expect(menuItem('New agent')).not.toHaveAttribute('aria-disabled', 'true');
  expect(menuItem('New workspace')).not.toHaveAttribute('aria-disabled', 'true');
  fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' });
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(
    screen.getByText('Running', { selector: '[role="status"] .badge__word' }),
  ).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Pause' })).toBeDisabled();
  await act(() => vi.advanceTimersByTimeAsync(4999));
  expect(screen.getByRole('button', { name: 'Pause' })).toBeDisabled();
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(screen.getByRole('button', { name: 'Pause' })).toBeEnabled();
  expect(screen.queryByText(/Saving started/)).not.toBeInTheDocument();
  expect(readSandbox).toHaveBeenCalledTimes(4);
});

it('keeps loaded content on a failed refresh but holds stale Pause eligibility until recovery', async () => {
  vi.useFakeTimers();
  const readSandbox = vi
    .fn()
    .mockResolvedValueOnce(sandboxFixture())
    .mockRejectedValueOnce(new TypeError('temporarily unavailable'))
    .mockResolvedValue(sandboxFixture());
  lifecyclePage(readSandbox);
  await act(async () => {});
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(screen.getByRole('heading', { name: 'Atlas' })).toBeInTheDocument();
  expect(screen.getByRole('link', { name: 'Agent one' })).toBeInTheDocument();
  expect(screen.getByRole('alert')).toHaveTextContent('Reconnecting');
  expect(screen.getByRole('button', { name: 'Pause' })).toBeDisabled();
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Pause' })).toBeEnabled();
});

it('does not overlap reads and defers hidden-page refresh until visible', async () => {
  vi.useFakeTimers();
  let resolveRead: (sandbox: SandboxDetail) => void = () => {};
  const readSandbox = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<SandboxDetail>((resolve) => {
          resolveRead = resolve;
        }),
    )
    .mockResolvedValue(sandboxFixture());
  const view = lifecyclePage(readSandbox);
  await act(() => vi.advanceTimersByTimeAsync(9999));
  expect(readSandbox).toHaveBeenCalledTimes(1);
  await act(async () => {
    resolveRead(sandboxFixture());
  });
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  act(() => document.dispatchEvent(new Event('visibilitychange', { bubbles: true })));
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(readSandbox).toHaveBeenCalledTimes(1);
  hidden.mockReturnValue(false);
  await act(async () => {
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  });
  expect(readSandbox).toHaveBeenCalledTimes(2);
  view.unmount();
  await act(() => vi.advanceTimersByTimeAsync(15000));
  expect(readSandbox).toHaveBeenCalledTimes(2);
});

it.each(['active', 'paused'] as const)(
  'holds %s lifecycle controls when eligibility is unreported',
  async (status) => {
    lifecyclePage(async () => ({ ...sandboxFixture(status), lifecycle: undefined }));
    expect(
      await screen.findByRole('button', { name: status === 'paused' ? 'Resume' : 'Pause' }),
    ).toBeDisabled();
    expect(screen.getByText('Action availability is not reported.')).toBeInTheDocument();
  },
);

it.each(['active'] as const)(
  'allows normal child creation from a %s parent without an explicit revive action',
  async (status) => {
    const onAction = vi.fn();
    render(
      <SandboxPage
        client={agentClient({ readSandbox: async () => sandboxFixture(status) })}
        sandboxId="sbx_1"
        revision={0}
        permissions={{ ...permissions, createWorkspace: true, createAgent: true }}
        busy={false}
        onAction={onAction}
        onNavigate={vi.fn()}
      />,
    );
    await screen.findByRole('heading', { name: 'Atlas' });
    expect(
      screen.queryByRole('button', { name: 'New agent in this Sandbox' }),
    ).not.toBeInTheDocument();
    openMoreActions();
    expect(menuItem('New agent')).not.toHaveAttribute('aria-disabled', 'true');
    fireEvent.click(menuItem('New workspace'));
    openMoreActions();
    fireEvent.click(menuItem('New agent'));
    fireEvent.click(screen.getByRole('tab', { name: 'Machine' }));
    const here = await screen.findByRole('button', { name: 'New agent in chrono-bot' });
    expect(here).toBeEnabled();
    here.click();
    expect(onAction.mock.calls).toEqual([
      [{ kind: 'new_workspace', sandboxId: 'sbx_1' }],
      [{ kind: 'new_agent', sandboxId: 'sbx_1', sandboxLabel: 'Atlas' }],
      [{ kind: 'new_agent', workspaceId: 'wsp_1', workspaceLabel: 'chrono-bot' }],
    ]);
  },
);

it.each(['paused', 'reviving', 'rotating', 'provisioning', 'pausing', 'retiring'] as const)(
  'keeps child creation disabled for a %s parent',
  async (status) => {
    render(
      <SandboxPage
        client={agentClient({ readSandbox: async () => sandboxFixture(status) })}
        sandboxId="sbx_1"
        revision={0}
        permissions={{ ...permissions, createWorkspace: true, createAgent: true }}
        busy={false}
        onAction={vi.fn()}
        onNavigate={vi.fn()}
      />,
    );
    await screen.findByRole('heading', { name: 'Atlas' });
    openMoreActions();
    expect(menuItem('New agent')).toHaveAttribute('aria-disabled', 'true');
    expect(menuItem('New workspace')).toHaveAttribute('aria-disabled', 'true');
    fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' });
    fireEvent.click(screen.getByRole('tab', { name: 'Machine' }));
    if (['paused', 'pausing', 'reviving', 'rotating'].includes(status)) {
      expect(await screen.findByRole('button', { name: 'New agent in chrono-bot' })).toBeDisabled();
      fireEvent.click(screen.getByRole('tab', { name: 'Overview' }));
      expect(await screen.findByRole('link', { name: 'Agent one' })).toBeVisible();
    } else {
      expect(
        screen.queryByRole('button', { name: 'New agent in chrono-bot' }),
      ).not.toBeInTheDocument();
      expect(screen.queryByRole('link', { name: 'Agent one' })).not.toBeInTheDocument();
      expect(
        screen.getByText(
          status === 'retiring'
            ? 'Workspaces are no longer available in this Sandbox.'
            : 'Workspaces appear here when the Sandbox is ready.',
        ),
      ).toBeInTheDocument();
    }
    if (status === 'paused') {
      expect(screen.getByRole('button', { name: 'Resume' })).toBeEnabled();
      expect(screen.getByText(/Your work is preserved/)).toBeInTheDocument();
    }
  },
);

it.each(['atlas', 'boreal'])(
  'opens the retained failed repository Workspace for %s while creation is disabled',
  async (name) => {
    const sandboxId = `sbx_${name}`;
    const opaquePath = '/workspaces/ac12ac12ac12ac12ac12ac12ac12ac12';
    const pathVisible = name === 'atlas';
    const workspace = {
      ...workspaceFixture(),
      id: `wsp_${name}`,
      sandboxId,
      name: `${name}-repository`,
      status: 'failed' as const,
      path: pathVisible ? `/workspaces/${name}` : opaquePath,
      agents: [],
      worktrees: [],
      agentCount: 0,
      worktreeCount: 0,
    };
    const sandbox = { ...sandboxFixture('failed'), id: sandboxId, workspaces: [workspace] };
    const onNavigate = vi.fn();
    render(
      <SandboxPage
        client={agentClient({
          readSandbox: async () => sandbox,
          readWorkspace: async () => workspace,
        })}
        sandboxId={sandboxId}
        revision={0}
        permissions={{ ...permissions, createWorkspace: true, createAgent: true }}
        busy={false}
        onAction={vi.fn()}
        onNavigate={onNavigate}
      />,
    );
    fireEvent.click(await screen.findByRole('tab', { name: 'Machine' }));
    const link = await screen.findByRole('link', {
      name: pathVisible ? workspace.path : workspace.name,
    });
    expect(link).toHaveAttribute('href', `/workspaces/${workspace.id}`);
    const workspaces = screen.getByRole('region', { name: 'Workspace list' });
    expect(workspaces).toHaveTextContent('Needs attention');
    expect(workspaces).not.toHaveTextContent(opaquePath);
    expect(screen.getByRole('button', { name: 'Add workspace' })).toBeDisabled();
    expect(screen.getByRole('button', { name: `New agent in ${workspace.name}` })).toBeDisabled();
    fireEvent.click(link);
    expect(onNavigate).toHaveBeenCalledWith({ kind: 'workspace', workspaceId: workspace.id });
  },
);

function sharingViews(capabilities: readonly string[]) {
  const fetch = vi.fn(async (input: RequestInfo | URL) => {
    const path = new URL(String(input)).pathname;
    if (path.includes('/resource-access/'))
      return Response.json({ capabilities, revalidate_at: null, policy_revision: 1 });
    if (path.endsWith('/organizations')) return Response.json({ items: [] });
    if (path.includes('/resource-shares/')) return Response.json({ items: [] });
    throw new Error(`Unexpected resource request ${path}`);
  });
  return { fetch, client: createClient({ baseUrl: 'https://fixture.invalid', fetch }) };
}

it.each([
  [['view_details', 'manage_sharing'], true],
  [['view_details'], false],
] as const)(
  'lists Sharing in More actions only with current authority (%j)',
  async (capabilities, allowed) => {
    const views = sharingViews(capabilities);
    render(
      <SandboxPage
        client={agentClient({ resourceViews: views.client })}
        sandboxId="sbx_1"
        revision={0}
        permissions={permissions}
        busy={false}
        onAction={vi.fn()}
        onNavigate={vi.fn()}
      />,
    );
    await screen.findByRole('button', { name: 'More actions' });
    await waitFor(() => expect(views.fetch).toHaveBeenCalled());
    await act(async () => {});
    openMoreActions();
    if (!allowed) {
      expect(screen.queryByRole('menuitem', { name: 'Sharing' })).not.toBeInTheDocument();
      return;
    }
    fireEvent.click(menuItem('Sharing'));
    expect(await screen.findByRole('dialog', { name: 'Sandbox sharing' })).toBeInTheDocument();
    expect(screen.getByText('Sharing applies to the whole Sandbox.')).toBeInTheDocument();
  },
);

it('deletes from the last More actions row and explains held header actions', async () => {
  const onAction = vi.fn();
  render(
    <SandboxPage
      client={agentClient({
        readSandbox: async () => ({
          ...sandboxFixture(),
          lifecycle: {
            pause: { allowed: false, reason: 'work_in_progress' },
            revive: { allowed: false, reason: 'not_paused' },
            operation: { opId: 'pause-observed', opKind: 'pause_sandbox', phase: 'executing' },
          },
        }),
      })}
      sandboxId="sbx_1"
      revision={0}
      permissions={{ ...permissions, createAgent: true, createWorkspace: true }}
      busy={false}
      onAction={onAction}
      onNavigate={vi.fn()}
    />,
  );
  await screen.findByRole('heading', { name: 'Atlas' });
  expect(screen.getByRole('button', { name: 'Pause' })).toHaveAccessibleDescription(
    'Sandbox work is in progress. This action will be available when it finishes.',
  );
  openMoreActions();
  const agent = menuItem('New agent');
  expect(agent).toHaveAttribute('aria-disabled', 'true');
  expect(agent).toHaveTextContent('Wait for the current Sandbox operation to finish.');
  fireEvent.click(agent);
  const items = screen.getAllByRole('menuitem');
  expect(items.at(-1)).toBe(menuItem('Delete Sandbox'));
  expect(menuItem('Delete Sandbox')).toHaveAttribute('aria-disabled', 'true');
  expect(menuItem('Delete Sandbox')).toHaveTextContent(
    'Wait for the current Sandbox operation to finish.',
  );
  fireEvent.click(menuItem('Delete Sandbox'));
  expect(onAction).not.toHaveBeenCalled();
});

it('dispatches Delete Sandbox for an available Sandbox', async () => {
  const onAction = vi.fn();
  render(
    <SandboxPage
      client={agentClient()}
      sandboxId="sbx_1"
      revision={0}
      permissions={permissions}
      busy={false}
      onAction={onAction}
      onNavigate={vi.fn()}
    />,
  );
  fireEvent.click(await screen.findByRole('button', { name: 'More actions' }));
  fireEvent.click(menuItem('Delete Sandbox'));
  expect(onAction).toHaveBeenCalledWith(
    { kind: 'delete_sandbox', sandboxId: 'sbx_1' },
    undefined,
    expect.any(Function),
  );
});
