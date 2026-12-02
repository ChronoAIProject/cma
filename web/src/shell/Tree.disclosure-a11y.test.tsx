import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { navigationFixture, sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { SandboxTree } from '../resources/SandboxTree';
import {
  agent as sharedAgent,
  fixture as sharedFixture,
  sandbox as sharedSandbox,
  workspace as sharedWorkspace,
} from '../resources/SharedHierarchy.fixture';
import { Tree, type TreePermissions } from './Tree';
import { renderTree } from './Tree.test-support';
import { TreeRow } from './TreeRow';
import type { NavigationSandbox } from './navigation';

const FULL_ACCESS: TreePermissions = {
  createWorkspace: true,
  createAgent: true,
  pauseSandbox: true,
  deleteSandbox: true,
  removeWorkspace: true,
  stopAgent: true,
  deleteAgent: true,
  exportHistory: true,
};

function repeatedWorkspacesFixture(): readonly NavigationSandbox[] {
  const pausedBase = sandboxFixture('paused');
  const activeBase = sandboxFixture('active');
  const baseWorkspace = workspaceFixture('paused');
  const baseAgent = baseWorkspace.agents[0]!;

  const makeEntry = ({
    sandboxId,
    sandboxName,
    sandboxStatus,
    workspaceId,
    workspacePath,
    agentId,
    agentTitle,
    workspaceStatus = 'ready',
  }: {
    sandboxId: string;
    sandboxName: string;
    sandboxStatus: 'paused' | 'active' | 'failed';
    workspaceId: string;
    workspacePath: string;
    agentId: string;
    agentTitle: string;
    workspaceStatus?: 'ready' | 'failed';
  }): NavigationSandbox => {
    const template = sandboxStatus === 'active' ? activeBase : pausedBase;
    const workspace = {
      ...baseWorkspace,
      id: workspaceId,
      sandboxId,
      name: workspacePath.split('/').at(-1) ?? 'workspace',
      path: workspacePath,
      status: workspaceStatus,
      agents: [
        {
          ...baseAgent,
          id: agentId,
          sandboxId,
          workspaceId,
          title: agentTitle,
          status: sandboxStatus === 'active' ? ('ready' as const) : ('paused' as const),
        },
      ],
    };
    return {
      sandbox: {
        ...template,
        id: sandboxId,
        name: sandboxName,
        status: sandboxStatus,
        workspaces: [workspace],
      },
      workspaces: [workspace],
    };
  };

  return [
    makeEntry({
      sandboxId: 'sbx_alpha_111111111111111111111111',
      sandboxName: 'New task sandbox',
      sandboxStatus: 'paused',
      workspaceId: 'wsp_aaaa111111111111111111ce74e6',
      workspacePath: '/home/cma/workspace',
      agentId: 'agt_alpha_111111',
      agentTitle: 'Alpha private conversation title',
    }),
    makeEntry({
      sandboxId: 'sbx_beta_222222222222222222222222',
      sandboxName: 'New task sandbox',
      sandboxStatus: 'paused',
      workspaceId: 'wsp_bbbb2222222222222222229912ab',
      workspacePath: '/home/cma/workspace',
      agentId: 'agt_beta_222222',
      agentTitle: 'Beta private conversation title',
    }),
    makeEntry({
      sandboxId: 'sbx_gamma_333333333333333333333333',
      sandboxName: 'Review Sandbox',
      sandboxStatus: 'paused',
      workspaceId: 'wsp_cccc3333333333333333334455ff',
      workspacePath: '/home/cma/workspace',
      agentId: 'agt_gamma_333333',
      agentTitle: 'Gamma task',
    }),
    makeEntry({
      sandboxId: 'sbx_delta_444444444444444444444444',
      sandboxName: 'Unique Sandbox',
      sandboxStatus: 'active',
      workspaceId: 'wsp_dddd444444444444444444778899',
      workspacePath: '/home/cma/unique-repo',
      agentId: 'agt_delta_444444',
      agentTitle: 'Unique task',
    }),
  ];
}

function controlledRegion(control: HTMLElement): HTMLElement {
  const id = control.getAttribute('aria-controls');
  expect(id).toBeTruthy();
  expect(id).not.toMatch(/\s/);
  const target = document.getElementById(id!);
  expect(target).not.toBeNull();
  return target!;
}

describe('Environments tree workspace disambiguation (#4861)', () => {
  it('assigns unique deterministic names to repeated Workspace disclosure and row buttons using the Options helper', async () => {
    const user = userEvent.setup();
    const onAction = vi.fn();
    const items = repeatedWorkspacesFixture();

    renderTree({ view: 'sandbox', items, onAction });

    const pausedTree = screen.getByRole('tree', { name: 'Paused sandboxes' });
    const disclosureButtons = within(pausedTree).getAllByRole('button', {
      name: /^Collapse \/home\/cma\/workspace/,
    });
    expect(disclosureButtons).toHaveLength(3);
    const disclosureNames = disclosureButtons.map((button) => button.getAttribute('aria-label'));
    expect(new Set(disclosureNames).size).toBe(3);
    expect(disclosureNames).toEqual([
      'Collapse /home/cma/workspace, New task sandbox, ID ce74e6',
      'Collapse /home/cma/workspace, New task sandbox, ID 9912ab',
      'Collapse /home/cma/workspace, Review Sandbox, ID 4455ff',
    ]);

    const workspaceRows = [
      'wsp_aaaa111111111111111111ce74e6',
      'wsp_bbbb2222222222222222229912ab',
      'wsp_cccc3333333333333333334455ff',
    ].map((id) => pausedTree.querySelector<HTMLElement>(`[data-node-id="workspace:${id}"]`)!);

    const rowButtons = workspaceRows.map((row) =>
      within(row).getByRole('button', { name: /^\/home\/cma\/workspace/ }),
    );
    const rowButtonNames = rowButtons.map((button) => button.textContent);
    expect(new Set(rowButtonNames).size).toBe(3);

    for (const [index, shortId] of ['ce74e6', '9912ab', '4455ff'].entries()) {
      const row = workspaceRows[index]!;
      const visibleName = row.querySelector('.tree-row__name');
      expect(visibleName).toHaveTextContent('/home/cma/workspace');
      expect(visibleName).toHaveAttribute('title', '/home/cma/workspace');

      const expectedSuffix =
        index === 2 ? `Review Sandbox, ID ${shortId}` : `New task sandbox, ID ${shortId}`;
      const optionsButton = within(row).getByRole('button', {
        name: `Options for /home/cma/workspace, ${expectedSuffix}`,
      });
      expect(optionsButton).toBeInTheDocument();
      expect(rowButtons[index]!.textContent).toContain(`/home/cma/workspace ${expectedSuffix}`);
      expect(rowButtons[index]!.textContent).not.toContain('wsp_aaaa');
      expect(rowButtons[index]!.textContent).not.toContain('private conversation title');
    }

    // Unique Workspace path stays concise.
    const liveTree = screen.getByRole('tree', { name: 'Live sandboxes' });
    expect(
      within(liveTree).getByRole('button', { name: 'Collapse /home/cma/unique-repo' }),
    ).toBeInTheDocument();
    expect(
      within(liveTree).getByRole('button', { name: 'Options for /home/cma/unique-repo' }),
    ).toBeInTheDocument();

    // Collapsing one repeated Workspace affects only that branch and preserves Options focus return.
    await user.click(disclosureButtons[0]!);
    expect(screen.queryByText('Alpha private conversation title')).not.toBeInTheDocument();
    expect(screen.getByText('Beta private conversation title')).toBeVisible();
    expect(screen.getByText('Gamma task')).toBeVisible();
    expect(
      within(pausedTree).getByRole('button', {
        name: 'Expand /home/cma/workspace, New task sandbox, ID ce74e6',
      }),
    ).toHaveAttribute('aria-expanded', 'false');

    // Keyboard navigation on treeitems remains intact.
    const firstWorkspaceRow = workspaceRows[0]!;
    firstWorkspaceRow.focus();
    await user.keyboard('{ArrowRight}');
    expect(screen.getByText('Alpha private conversation title')).toBeVisible();
    await user.keyboard('{ArrowLeft}');
    expect(screen.queryByText('Alpha private conversation title')).not.toBeInTheDocument();

    // Options menu association and Escape focus-return stay intact.
    const secondOptions = within(pausedTree).getByRole('button', {
      name: 'Options for /home/cma/workspace, New task sandbox, ID 9912ab',
    });
    await user.click(secondOptions);
    expect(
      screen.getByRole('menu', {
        name: 'Actions for /home/cma/workspace, New task sandbox, ID 9912ab',
      }),
    ).toBeVisible();
    await user.keyboard('{Escape}');
    expect(secondOptions.closest('[role="treeitem"]')).toHaveFocus();
  });

  it('disambiguates repeated failed Workspace links under different Sandboxes', () => {
    const failedItems = repeatedWorkspacesFixture()
      .slice(0, 2)
      .map((entry) => ({
        sandbox: { ...entry.sandbox, status: 'failed' as const },
        workspaces: entry.workspaces.map((ws) => ({ ...ws, status: 'failed' as const })),
      }));

    renderTree({ view: 'sandbox', items: failedItems });
    const links = screen.getAllByRole('link', { name: /^\/home\/cma\/workspace/ });
    expect(links).toHaveLength(2);
    expect(new Set(links.map((link) => link.textContent)).size).toBe(2);
    expect(links[0]!.textContent).toContain('ID ce74e6');
    expect(links[1]!.textContent).toContain('ID 9912ab');
  });
});

describe('Nested resource disclosure semantics (#4877)', () => {
  it('exposes synchronized aria-expanded and aria-controls across status, Sandbox, and Workspace levels', async () => {
    const user = userEvent.setup();
    const items = navigationFixture('active', 'ready').map((entry) => ({
      ...entry,
      sandbox: { ...entry.sandbox, id: 'sbx with space' },
      workspaces: entry.workspaces.map((ws) => ({
        ...ws,
        id: 'wsp with:colon',
        sandboxId: 'sbx with space',
      })),
    }));

    const view = renderTree({ view: 'sandbox', items });

    // 1. Status section disclosure
    const statusButton = screen.getByRole('button', { name: 'Collapse Live sandboxes' });
    expect(statusButton).toHaveAttribute('aria-expanded', 'true');
    const statusRegion = controlledRegion(statusButton);
    expect(statusRegion).not.toHaveAttribute('hidden');

    // 2. Nested Sandbox disclosure (level 1)
    const sandboxButton = screen.getByRole('button', { name: 'Collapse Atlas' });
    const sandboxRow = sandboxButton.closest('[role="treeitem"]')!;
    expect(sandboxButton).toHaveAttribute('aria-expanded', 'true');
    expect(sandboxRow).toHaveAttribute('aria-expanded', 'true');
    const sandboxRegion = controlledRegion(sandboxButton);
    expect(sandboxRegion).not.toHaveAttribute('hidden');

    // 3. Nested Workspace disclosure (level 2 — both chevron and row toggle button)
    const workspaceButton = screen.getByRole('button', { name: 'Collapse /workspaces/chrono-bot' });
    const workspaceRow = workspaceButton.closest<HTMLElement>('[role="treeitem"]')!;
    const workspaceLabelButton = within(workspaceRow).getByRole('button', {
      name: /^\/workspaces\/chrono-bot/,
    });
    expect(workspaceButton).toHaveAttribute('aria-expanded', 'true');
    expect(workspaceLabelButton).toHaveAttribute('aria-expanded', 'true');
    expect(workspaceRow).toHaveAttribute('aria-expanded', 'true');
    const workspaceRegion = controlledRegion(workspaceButton);
    expect(workspaceLabelButton).toHaveAttribute('aria-controls', workspaceRegion.id);
    expect(workspaceRegion).not.toHaveAttribute('hidden');
    expect(within(workspaceRegion).getByRole('link', { name: /Agent one/ })).toBeVisible();

    // Toggle Workspace via row button, verify both buttons & controlled region synchronize
    await user.click(workspaceLabelButton);
    expect(screen.getByRole('button', { name: 'Expand /workspaces/chrono-bot' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    expect(workspaceLabelButton).toHaveAttribute('aria-expanded', 'false');
    expect(workspaceRow).toHaveAttribute('aria-expanded', 'false');
    expect(document.getElementById(workspaceRegion.id)).toHaveAttribute('hidden');
    expect(screen.queryByRole('link', { name: /Agent one/ })).not.toBeInTheDocument();

    // Re-expand Workspace via disclosure chevron
    await user.click(screen.getByRole('button', { name: 'Expand /workspaces/chrono-bot' }));
    expect(screen.getByRole('button', { name: 'Collapse /workspaces/chrono-bot' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    expect(document.getElementById(workspaceRegion.id)).not.toHaveAttribute('hidden');
    expect(screen.getByRole('link', { name: /Agent one/ })).toBeVisible();

    // Toggle Sandbox disclosure and verify state persists across a data refresh + status regrouping
    await user.click(sandboxButton);
    const collapsedSandboxButton = screen.getByRole('button', { name: 'Expand Atlas' });
    expect(collapsedSandboxButton).toHaveAttribute('aria-expanded', 'false');
    expect(controlledRegion(collapsedSandboxButton)).toHaveAttribute('hidden');
    expect(screen.queryByText('/workspaces/chrono-bot')).not.toBeInTheDocument();

    const refreshedItems = items.map((entry) => ({
      ...entry,
      sandbox: {
        ...entry.sandbox,
        status: 'paused' as const,
        revision: entry.sandbox.revision + 1,
      },
    }));
    view.rerender(
      <Tree
        viewerId="viewer-one"
        view="sandbox"
        items={refreshedItems}
        route={{ kind: 'home' }}
        permissions={FULL_ACCESS}
        onNavigate={vi.fn()}
        onAction={vi.fn()}
      />,
    );

    const regroupedSandboxButton = screen.getByRole('button', { name: 'Expand Atlas' });
    expect(regroupedSandboxButton).toHaveAttribute('aria-expanded', 'false');
    expect(controlledRegion(regroupedSandboxButton)).toHaveAttribute('hidden');

    await user.click(regroupedSandboxButton);
    const expandedSandboxButton = screen.getByRole('button', { name: 'Collapse Atlas' });
    expect(expandedSandboxButton).toHaveAttribute('aria-expanded', 'true');
    expect(controlledRegion(expandedSandboxButton)).not.toHaveAttribute('hidden');
    expect(screen.getByRole('link', { name: /Agent one/ })).toBeVisible();
  });

  it('exposes aria-expanded and aria-controls on expandable TreeRow disclosures at levels 1, 2, and 3', async () => {
    const user = userEvent.setup();
    const toggles = [vi.fn(), vi.fn(), vi.fn()];

    render(
      <div role="tree" aria-label="Synthetic hierarchy">
        {([1, 2, 3] as const).map((level, index) => (
          <div key={level}>
            <TreeRow
              nodeId={`node:${level}`}
              level={level}
              label={`Level ${level} resource`}
              icon={null}
              expanded={index % 2 === 0}
              controlsId={`region-level-${level}`}
              onNavigate={vi.fn()}
              onToggle={toggles[index]}
            />
            <div id={`region-level-${level}`} hidden={index % 2 !== 0} />
          </div>
        ))}
      </div>,
    );

    for (const [index, level] of ([1, 2, 3] as const).entries()) {
      const expanded = index % 2 === 0;
      const button = screen.getByRole('button', {
        name: `${expanded ? 'Collapse' : 'Expand'} Level ${level} resource`,
      });
      expect(button).toHaveAttribute('aria-expanded', String(expanded));
      expect(button).toHaveAttribute('aria-controls', `region-level-${level}`);
      expect(button.closest('[role="treeitem"]')).toHaveAttribute(
        'aria-expanded',
        String(expanded),
      );
      await user.click(button);
      expect(toggles[index]).toHaveBeenCalledOnce();
    }
  });

  it('exposes aria-expanded and aria-controls on scoped SandboxTree and HierarchyTree disclosures', async () => {
    const user = userEvent.setup();
    const shared = sharedFixture();

    render(<SandboxTree client={shared.sdk} organization="org_research" onNavigate={vi.fn()} />);
    await screen.findByRole('link', { name: new RegExp(sharedAgent.title) });

    const groupButton = screen.getByRole('button', { name: 'Collapse Live sandboxes' });
    const sandboxButton = screen.getByRole('button', { name: `Collapse ${sharedSandbox.name}` });
    const workspaceButton = screen.getByRole('button', {
      name: `Collapse ${sharedWorkspace.name}`,
    });

    for (const button of [groupButton, sandboxButton, workspaceButton]) {
      expect(button).toHaveAttribute('aria-expanded', 'true');
      expect(controlledRegion(button)).not.toHaveAttribute('hidden');
    }

    await user.click(workspaceButton);
    const collapsedWorkspace = screen.getByRole('button', {
      name: `Expand ${sharedWorkspace.name}`,
    });
    expect(collapsedWorkspace).toHaveAttribute('aria-expanded', 'false');
    expect(controlledRegion(collapsedWorkspace)).toHaveAttribute('hidden');
    expect(
      screen.queryByRole('link', { name: new RegExp(sharedAgent.title) }),
    ).not.toBeInTheDocument();

    await user.click(sandboxButton);
    const collapsedSandbox = screen.getByRole('button', { name: `Expand ${sharedSandbox.name}` });
    expect(collapsedSandbox).toHaveAttribute('aria-expanded', 'false');
    expect(controlledRegion(collapsedSandbox)).toHaveAttribute('hidden');

    await user.click(groupButton);
    const collapsedGroup = screen.getByRole('button', { name: 'Expand Live sandboxes' });
    expect(collapsedGroup).toHaveAttribute('aria-expanded', 'false');
    expect(controlledRegion(collapsedGroup)).toHaveAttribute('hidden');
  });
});
