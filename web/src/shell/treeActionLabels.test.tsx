import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { navigationFixture, parkedRuntimeUpdateFixture } from '../test/hierarchy';
import { ManagerNavigation } from './ManagerNavigation';
import type { TreePermissions } from './Tree';
import { renderTree } from './Tree.test-support';
import { actionTargetContext, duplicateActionTargetLabels } from './treeActionLabels';

const FULL_PERMISSIONS: TreePermissions = {
  createWorkspace: true,
  createAgent: true,
  pauseSandbox: true,
  deleteSandbox: true,
  removeWorkspace: true,
  stopAgent: true,
  deleteAgent: true,
  exportHistory: true,
};

function duplicateAgentsFixture() {
  const [base] = navigationFixture('active', 'stopped');
  if (!base) throw new Error('fixture');
  const [workspace] = base.workspaces;
  if (!workspace) throw new Error('fixture');
  const [agent] = workspace.agents;
  if (!agent) throw new Error('fixture');

  const failedId = 'agt_c101098682bb45d3a24e1de1cbc2c2e6';
  const pausedId = 'agt_ecd147cad01a4648a1da2c02d09810e3';
  const stoppedId = 'agt_05e8a642319c4c80becb1fc741839208';
  const siblingStoppedId = 'agt_94a1b2c3d4e5f60718293a4b5c6d7e8f';
  const uniqueId = 'agt_55556666777788889999aaaabbbbcccc';

  return {
    ids: { failedId, pausedId, stoppedId, siblingStoppedId, uniqueId },
    items: [
      {
        sandbox: {
          ...parkedRuntimeUpdateFixture(),
          id: 'sbx_failed_111111111111111111111111',
          name: 'Alpha Sandbox',
          owner: 'viewer-one',
        },
        workspaces: [
          {
            ...workspace,
            id: 'wsp_failed_111111111111111111111111',
            sandboxId: 'sbx_failed_111111111111111111111111',
            path: '/workspaces/shared-app',
            name: 'shared-app',
            agents: [
              {
                ...agent,
                id: failedId,
                sandboxId: 'sbx_failed_111111111111111111111111',
                workspaceId: 'wsp_failed_111111111111111111111111',
                title: 'New Agent',
                status: 'stopped' as const,
                taskActivityAt: '2026-09-06T00:04:00Z',
              },
            ],
          },
        ],
      },
      {
        sandbox: {
          ...base.sandbox,
          id: 'sbx_paused_222222222222222222222222',
          name: 'Beta Sandbox',
          owner: 'viewer-one',
          status: 'paused' as const,
        },
        workspaces: [
          {
            ...workspace,
            id: 'wsp_paused_222222222222222222222222',
            sandboxId: 'sbx_paused_222222222222222222222222',
            path: '/workspaces/shared-app',
            name: 'shared-app',
            agents: [
              {
                ...agent,
                id: pausedId,
                sandboxId: 'sbx_paused_222222222222222222222222',
                workspaceId: 'wsp_paused_222222222222222222222222',
                title: 'New Agent',
                status: 'working' as const,
                taskActivityAt: '2026-09-06T00:03:00Z',
              },
            ],
          },
        ],
      },
      {
        sandbox: {
          ...base.sandbox,
          id: 'sbx_active_333333333333333333333333',
          name: 'Gamma Sandbox',
          owner: 'viewer-one',
          status: 'active' as const,
        },
        workspaces: [
          {
            ...workspace,
            id: 'wsp_active_333333333333333333333333',
            sandboxId: 'sbx_active_333333333333333333333333',
            path: '/workspaces/unique-repo',
            name: 'unique-repo',
            agents: [
              {
                ...agent,
                id: stoppedId,
                sandboxId: 'sbx_active_333333333333333333333333',
                workspaceId: 'wsp_active_333333333333333333333333',
                title: 'New Agent',
                status: 'stopped' as const,
                taskActivityAt: '2026-09-06T00:02:00Z',
              },
              {
                ...agent,
                id: siblingStoppedId,
                sandboxId: 'sbx_active_333333333333333333333333',
                workspaceId: 'wsp_active_333333333333333333333333',
                title: 'New Agent',
                status: 'stopped' as const,
                taskActivityAt: '2026-09-06T00:01:00Z',
              },
              {
                ...agent,
                id: uniqueId,
                sandboxId: 'sbx_active_333333333333333333333333',
                workspaceId: 'wsp_active_333333333333333333333333',
                title: 'Release audit',
                status: 'working' as const,
                taskActivityAt: '2026-09-06T00:05:00Z',
              },
            ],
          },
        ],
      },
    ],
  };
}

describe('duplicateActionTargetLabels', () => {
  it('omits unique labels and produces stable, deterministic names for duplicates without full IDs', () => {
    const a = {
      id: 'agt_c101098682bb45d3a24e1de1cbc2c2e6',
      label: 'New Agent',
      context: ['Paused'],
    };
    const b = {
      id: 'agt_05e8a642319c4c80becb1fc741839208',
      label: 'New agent',
      context: ['Stopped'],
    };
    const unique = {
      id: 'agt_55556666777788889999aaaabbbbcccc',
      label: 'Release audit',
      context: ['Working'],
    };

    const forward = duplicateActionTargetLabels([a, b, unique]);
    const reversed = duplicateActionTargetLabels([unique, b, a]);

    expect(forward.has(unique.id)).toBe(false);
    expect(forward.get(a.id)).toBe('New Agent, Paused, ID c2c2e6');
    expect(forward.get(b.id)).toBe('New agent, Stopped, ID 839208');
    expect(reversed.get(a.id)).toBe(forward.get(a.id));
    expect(reversed.get(b.id)).toBe(forward.get(b.id));
    expect(forward.get(a.id)).not.toContain(a.id);
    expect(forward.get(b.id)).not.toContain(b.id);
  });

  it('disambiguates identical trailing ID suffixes deterministically', () => {
    const first = {
      id: 'agt_aaaa0000000000000000000000abcdef',
      label: 'New Agent',
      context: ['Stopped'],
    };
    const second = {
      id: 'agt_bbbb0000000000000000000000abcdef',
      label: 'New Agent',
      context: ['Stopped'],
    };
    const labels = duplicateActionTargetLabels([first, second]);
    expect(labels.get(first.id)).toBeDefined();
    expect(labels.get(second.id)).toBeDefined();
    expect(labels.get(first.id)).not.toBe(labels.get(second.id));
    expect(labels.get(first.id)).not.toContain(first.id);
    expect(labels.get(second.id)).not.toContain(second.id);
  });

  it('extracts only the disambiguation suffix via actionTargetContext', () => {
    expect(actionTargetContext('/home/cma/workspace', undefined)).toBeUndefined();
    expect(actionTargetContext('/home/cma/workspace', '/home/cma/workspace')).toBeUndefined();
    expect(
      actionTargetContext('/home/cma/workspace', '/home/cma/workspace, Alpha Sandbox, ID ce74e6'),
    ).toBe('Alpha Sandbox, ID ce74e6');
  });
});

describe('navigation option button disambiguation', () => {
  it('assigns unique option button and menu names to duplicate Agents in Tasks while keeping unique names clean', async () => {
    const user = userEvent.setup();
    const onAction = vi.fn();
    const { items, ids } = duplicateAgentsFixture();

    renderTree({ view: 'agent', items, onAction });

    // Expand failed runtime updates disclosure so all duplicate New Agent rows are visible.
    const failedToggle = screen.getByText(/1 update failed/);
    await user.click(failedToggle);

    const tree = screen.getByRole('tree', { name: 'Personal Agents' });
    const optionButtons = within(tree).getAllByRole('button', { name: /^Options for / });
    const names = optionButtons.map((button) => button.getAttribute('aria-label'));

    expect(optionButtons).toHaveLength(5);
    expect(new Set(names).size).toBe(5);
    expect(names).toContain('Options for Release audit');
    expect(names).not.toContain('Options for New Agent');

    for (const button of optionButtons) {
      const label = button.getAttribute('aria-label') ?? '';
      for (const fullId of Object.values(ids)) {
        expect(label).not.toContain(fullId);
      }
      // Flat personal tasks list does not leak Sandbox names.
      expect(label).not.toMatch(/Alpha Sandbox|Beta Sandbox|Gamma Sandbox/);
    }

    const failedButton = within(tree).getByRole('button', {
      name: 'Options for New Agent, Stopped, Runtime update failed, ID c2c2e6',
    });
    expect(failedButton).toHaveAttribute('title', 'Options for New Agent');

    const pausedButton = within(tree).getByRole('button', {
      name: 'Options for New Agent, Paused, ID 9810e3',
    });
    expect(pausedButton).toHaveAttribute('title', 'Options for New Agent');

    const stoppedOne = within(tree).getByRole('button', {
      name: 'Options for New Agent, Stopped, ID 839208',
    });
    const stoppedTwo = within(tree).getByRole('button', {
      name: 'Options for New Agent, Stopped, ID 6d7e8f',
    });
    expect(stoppedOne).toHaveAttribute('title', 'Options for New Agent');
    expect(stoppedTwo).toHaveAttribute('title', 'Options for New Agent');

    // Menu association, focus return on Escape, and exact Agent ID dispatch stay intact.
    await user.click(stoppedTwo);
    const menu = screen.getByRole('menu', {
      name: 'Actions for New Agent, Stopped, ID 6d7e8f',
    });
    expect(menu).toBeVisible();
    await user.keyboard('{Escape}');
    expect(stoppedTwo).toHaveFocus();

    await user.click(stoppedTwo);
    await user.click(screen.getByRole('menuitem', { name: 'Delete' }));
    expect(onAction).toHaveBeenCalledExactlyOnceWith({
      kind: 'delete_agent',
      agentId: ids.siblingStoppedId,
    });
  });

  it('disambiguates duplicate Agents, Workspaces, and Sandboxes in the Environments tree', async () => {
    const user = userEvent.setup();
    const onAction = vi.fn();
    const { items, ids } = duplicateAgentsFixture();

    // Also duplicate a Sandbox name to verify Sandbox-level disambiguation alongside Agents/Workspaces.
    const duplicatedSandboxItems = items.map((entry, index) =>
      index === 1 ? { ...entry, sandbox: { ...entry.sandbox, name: 'Gamma Sandbox' } } : entry,
    );

    renderTree({
      view: 'sandbox',
      items: duplicatedSandboxItems,
      onAction,
      groupDirectories: true,
    });

    const optionButtons = screen.getAllByRole('button', { name: /^Options for / });
    const names = optionButtons.map((button) => button.getAttribute('aria-label'));

    expect(new Set(names).size).toBe(optionButtons.length);
    expect(names).toContain('Options for Alpha Sandbox');
    expect(names).toContain('Options for /workspaces/unique-repo');
    expect(names).toContain('Options for Release audit');
    expect(names).not.toContain('Options for New Agent');
    expect(names).not.toContain('Options for Gamma Sandbox');
    expect(names).not.toContain('Options for /workspaces/shared-app');

    const firstStopped = screen.getByRole('button', {
      name: 'Options for New Agent, Stopped, unique-repo, Gamma Sandbox',
    });
    const secondStopped = screen.getByRole('button', {
      name: 'Options for New Agent, Stopped, unique-repo, Gamma Sandbox, item 2',
    });
    expect(firstStopped).toHaveAttribute('title', 'Options for New Agent');
    expect(secondStopped).toHaveAttribute('title', 'Options for New Agent');

    await user.click(firstStopped);
    expect(
      screen.getByRole('menu', {
        name: 'Actions for New Agent, Stopped, unique-repo, Gamma Sandbox',
      }),
    ).toBeVisible();
    await user.keyboard('{Escape}');
    expect(firstStopped).toHaveFocus();

    await user.click(firstStopped);
    await user.click(screen.getByRole('menuitem', { name: 'Delete' }));
    expect(onAction).toHaveBeenCalledExactlyOnceWith({
      kind: 'delete_agent',
      agentId: ids.stoppedId,
    });
  });

  it('keeps distinct option names across both Tasks and Environments views in ManagerNavigation', async () => {
    const user = userEvent.setup();
    const { items } = duplicateAgentsFixture();

    render(
      <ManagerNavigation
        scope=""
        route={{ kind: 'agent_manager' }}
        viewerId="viewer-one"
        permissions={FULL_PERMISSIONS}
        pending={false}
        busySandboxIds={new Set()}
        deletingSandboxIds={new Set()}
        onScope={vi.fn()}
        onViewDeletion={vi.fn()}
        onNavigate={vi.fn()}
        onAction={vi.fn()}
        navigation={{ status: 'ready', items, refresh: vi.fn(), refreshFromEvent: vi.fn() }}
      />,
    );

    const taskOptionNames = screen
      .getAllByRole('button', { name: /^Options for / })
      .map((button) => button.getAttribute('aria-label'));
    expect(new Set(taskOptionNames).size).toBe(taskOptionNames.length);
    expect(taskOptionNames).not.toContain('Options for New Agent');

    await user.click(screen.getByRole('button', { name: 'Environments' }));

    const envOptionNames = screen
      .getAllByRole('button', { name: /^Options for / })
      .map((button) => button.getAttribute('aria-label'));
    expect(new Set(envOptionNames).size).toBe(envOptionNames.length);
    expect(envOptionNames).not.toContain('Options for New Agent');
  });
});
