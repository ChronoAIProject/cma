import { expect, test, type Locator, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import type { SandboxDetail, WorkspaceDetail } from '../src/api-client';

interface EntrySpec {
  readonly sandboxId: string;
  readonly sandboxName: string;
  readonly sandboxStatus: 'active' | 'paused';
  readonly workspaceId: string;
  readonly workspacePath: string;
  readonly agentId: string;
  readonly agentTitle: string;
}

const ENTRIES: readonly EntrySpec[] = [
  {
    sandboxId: 'sbx_alpha_111111111111111111111111',
    sandboxName: 'New task sandbox',
    sandboxStatus: 'paused',
    workspaceId: 'wsp_aaaa111111111111111111ce74e6',
    workspacePath: '/home/cma/workspace',
    agentId: 'agt_alpha_111111',
    agentTitle: 'Alpha paused task',
  },
  {
    sandboxId: 'sbx_beta_222222222222222222222222',
    sandboxName: 'New task sandbox',
    sandboxStatus: 'paused',
    workspaceId: 'wsp_bbbb2222222222222222229912ab',
    workspacePath: '/home/cma/workspace',
    agentId: 'agt_beta_222222',
    agentTitle: 'Beta paused task',
  },
  {
    sandboxId: 'sbx_gamma_333333333333333333333333',
    sandboxName: 'Agent runner sandbox',
    sandboxStatus: 'active',
    workspaceId: 'wsp_cccc3333333333333333334455ff',
    workspacePath: '/home/cma/workspace',
    agentId: 'agt_gamma_333333',
    agentTitle: 'Gamma live task',
  },
  {
    sandboxId: 'sbx_delta_444444444444444444444444',
    sandboxName: 'Unique sandbox',
    sandboxStatus: 'active',
    workspaceId: 'wsp_dddd444444444444444444778899',
    workspacePath: '/home/cma/unique-repo',
    agentId: 'agt_delta_444444',
    agentTitle: 'Unique live task',
  },
];

function buildFixtureData(boundary: LocalStartup, revision: number) {
  const sandboxes: SandboxDetail[] = [];
  const workspaces = new Map<string, WorkspaceDetail>();
  const baseWorkspace = boundary.workspace;
  const baseWorktree = baseWorkspace.worktrees[0]!;
  const baseAgent = baseWorkspace.agents[0]!;

  for (const spec of ENTRIES) {
    const worktreeId = `wkt_${spec.agentId}`;
    const workspaceDetail: WorkspaceDetail = {
      ...baseWorkspace,
      id: spec.workspaceId,
      sandbox_id: spec.sandboxId,
      name: spec.workspacePath.split('/').at(-1) ?? 'workspace',
      path: spec.workspacePath,
      status: 'ready',
      revision,
      worktrees: [
        {
          ...baseWorktree,
          id: worktreeId,
          sandbox_id: spec.sandboxId,
          workspace_id: spec.workspaceId,
          agent_id: spec.agentId,
        },
      ],
      agents: [
        {
          ...baseAgent,
          id: spec.agentId,
          worktree_id: worktreeId,
          sandbox_id: spec.sandboxId,
          workspace_id: spec.workspaceId,
          status: spec.sandboxStatus === 'paused' ? 'paused' : 'ready',
          title: spec.agentTitle,
          updated_at: localTime,
        },
      ],
    };
    workspaces.set(spec.workspaceId, workspaceDetail);
    sandboxes.push({
      ...boundary.sandbox,
      id: spec.sandboxId,
      name: spec.sandboxName,
      status: spec.sandboxStatus,
      revision,
      lifecycle: {
        pause:
          spec.sandboxStatus === 'active'
            ? { allowed: true }
            : { allowed: false, reason: 'not_active' },
        revive:
          spec.sandboxStatus === 'paused'
            ? { allowed: true }
            : { allowed: false, reason: 'not_paused' },
      },
      workspaces: [
        {
          ...boundary.sandbox.workspaces[0]!,
          id: spec.workspaceId,
          sandbox_id: spec.sandboxId,
          name: workspaceDetail.name,
          status: 'ready',
          worktree_count: 1,
          agent_count: 1,
        },
      ],
    });
  }

  return { sandboxes, workspaces };
}

async function setupEnvironmentsFixture(page: Page, baseURL: string) {
  const boundary = new LocalStartup();
  let revision = 1;
  let sandboxReads = 0;
  await boundary.route(page, baseURL);

  await page.route('**/*', async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    if (url.origin !== baseURL || !url.pathname.startsWith('/api/')) return route.fallback();
    if (request.method() !== 'GET') return route.fallback();
    const { sandboxes, workspaces } = buildFixtureData(boundary, revision);
    const reply = (json: unknown) => route.fulfill({ json });

    if (url.pathname === '/api/v1/sandboxes') {
      sandboxReads += 1;
      return reply({ items: sandboxes });
    }
    const sandbox = sandboxes.find((entry) => url.pathname === `/api/v1/sandboxes/${entry.id}`);
    if (sandbox) return reply(sandbox);
    const sandboxForWorkspaces = sandboxes.find(
      (entry) => url.pathname === `/api/v1/sandboxes/${entry.id}/workspaces`,
    );
    if (sandboxForWorkspaces) return reply({ items: sandboxForWorkspaces.workspaces });
    for (const [id, detail] of workspaces) {
      if (url.pathname === `/api/v1/workspaces/${id}`) return reply(detail);
    }
    const provenanceMatch = /^\/api\/v1\/agents\/([^/]+)\/provenance$/.exec(url.pathname);
    if (provenanceMatch) {
      return reply({
        agent_id: provenanceMatch[1],
        created_at: localTime,
        creation_origin: 'manual',
      });
    }
    const channelMatch = /^\/api\/v1\/agents\/([^/]+)\/channel-usage$/.exec(url.pathname);
    if (channelMatch) {
      return reply({
        agent_id: channelMatch[1],
        channel_usage: {
          active: false,
          has_history: false,
          first_used_at: null,
          last_used_at: null,
        },
      });
    }
    const agentMatch = /^\/api\/v1\/agents\/([^/]+)$/.exec(url.pathname);
    if (agentMatch) {
      const spec = ENTRIES.find((entry) => entry.agentId === agentMatch[1]);
      if (spec) {
        const sandboxDetail = sandboxes.find((entry) => entry.id === spec.sandboxId)!;
        const workspaceDetail = workspaces.get(spec.workspaceId)!;
        return reply({
          ...boundary.agent,
          id: spec.agentId,
          title: spec.agentTitle,
          status: spec.sandboxStatus === 'paused' ? 'paused' : 'ready',
          sandbox: sandboxDetail,
          workspace: workspaceDetail,
          worktree: workspaceDetail.worktrees[0]!,
        });
      }
    }
    return route.fallback();
  });

  return {
    boundary,
    bumpRevision: () => {
      revision += 1;
    },
    reads: () => sandboxReads,
  };
}

async function inspectDisclosureButtons(tree: Locator) {
  return tree.evaluate((root) => {
    const buttons = Array.from(
      root.querySelectorAll<HTMLButtonElement>(
        'button.resource-tree__heading, button.tree-row__disclosure, button.tree-row__label',
      ),
    );
    return buttons.map((button) => {
      const ariaExpanded = button.getAttribute('aria-expanded');
      const ariaControls = button.getAttribute('aria-controls');
      const target = ariaControls ? document.getElementById(ariaControls) : null;
      return {
        className: button.className,
        ariaLabel: button.getAttribute('aria-label'),
        ariaExpanded,
        ariaControls,
        hasWhitespaceInControls: ariaControls ? /\s/.test(ariaControls) : true,
        targetExists: target !== null,
        targetHidden: target ? target.hidden : null,
      };
    });
  });
}

async function chromiumAxButtonNames(page: Page) {
  const cdp = await page.context().newCDPSession(page);
  try {
    const { nodes } = await cdp.send('Accessibility.getFullAXTree');
    return nodes
      .filter((node) => !node.ignored && node.role?.value === 'button')
      .map((node) => String(node.name?.value ?? '').trim())
      .filter((name) => name.length > 0);
  } finally {
    await cdp.detach();
  }
}

async function openEnvironments(page: Page, mobile: boolean) {
  await page.goto('/agent-manager');
  if (mobile) {
    const show = page.getByRole('button', { name: 'Show navigation', exact: true });
    await expect(show).toBeVisible();
    await show.click();
  }
  await page
    .getByRole('group', { name: 'Navigation view' })
    .getByRole('button', { name: 'Environments', exact: true })
    .click();
  const envTree = page.locator('.manager-navigation__list > div:not([hidden]) .resource-tree');
  await expect(envTree.getByRole('link', { name: /Gamma live task/ })).toBeVisible();
  await expect(envTree.getByRole('link', { name: /Alpha paused task/ })).toBeVisible();
  // Wait for provenance summaries ("1 manual") to load so repeated Workspace rows share identical state & facts.
  await expect(envTree.getByText('1 manual').first()).toBeVisible();
  return envTree;
}

for (const viewport of [
  { label: 'desktop 1440x900', width: 1440, height: 900, mobile: false },
  { label: 'mobile drawer 375x812', width: 375, height: 812, mobile: true },
]) {
  test.describe(viewport.label, () => {
    test.use({ viewport: { width: viewport.width, height: viewport.height } });

    test('LOCAL repeated Workspace names and nested disclosure semantics stay synchronized', async ({
      page,
      baseURL,
    }) => {
      const fixture = await setupEnvironmentsFixture(page, baseURL!);
      const envTree = await openEnvironments(page, viewport.mobile);

      // 1. Verify EVERY disclosure button has valid aria-expanded and aria-controls resolving in DOM (#4877).
      const initialControls = await inspectDisclosureButtons(envTree);
      expect(initialControls.length).toBeGreaterThanOrEqual(10);
      for (const control of initialControls) {
        expect(control.ariaExpanded).toBe('true');
        expect(control.ariaControls).toBeTruthy();
        expect(control.hasWhitespaceInControls).toBe(false);
        expect(control.targetExists).toBe(true);
        expect(control.targetHidden).toBe(false);
      }

      // 2. Inspect Chromium's real AXTree button names for Environments (#4861).
      const axButtonNames = await chromiumAxButtonNames(page);

      const collapseWorkspaceNames = axButtonNames.filter((name) =>
        name.startsWith('Collapse /home/cma/workspace'),
      );
      expect(collapseWorkspaceNames).toHaveLength(3);
      expect(new Set(collapseWorkspaceNames).size).toBe(3);
      expect(collapseWorkspaceNames).toEqual(
        expect.arrayContaining([
          'Collapse /home/cma/workspace, New task sandbox, ID ce74e6',
          'Collapse /home/cma/workspace, New task sandbox, ID 9912ab',
          'Collapse /home/cma/workspace, Agent runner sandbox, ID 4455ff',
        ]),
      );

      const workspaceRowButtonNames = axButtonNames.filter((name) =>
        name.startsWith('/home/cma/workspace'),
      );
      expect(workspaceRowButtonNames).toHaveLength(3);
      expect(new Set(workspaceRowButtonNames).size).toBe(3);
      expect(workspaceRowButtonNames).toEqual(
        expect.arrayContaining([
          '/home/cma/workspace New task sandbox, ID ce74e6 Paused 1 manual',
          '/home/cma/workspace New task sandbox, ID 9912ab Paused 1 manual',
          '/home/cma/workspace Agent runner sandbox, ID 4455ff Ready 1 manual',
        ]),
      );
      for (const name of [...collapseWorkspaceNames, ...workspaceRowButtonNames]) {
        expect(name).not.toContain('wsp_aaaa');
        expect(name).not.toContain('wsp_bbbb');
        expect(name).not.toContain('wsp_cccc');
      }

      // Visible Workspace labels remain concise "/home/cma/workspace".
      const visibleRepeatedPaths = envTree.locator('.tree-row__name', {
        hasText: '/home/cma/workspace',
      });
      await expect(visibleRepeatedPaths).toHaveCount(3);
      for (let i = 0; i < 3; i += 1) {
        await expect(visibleRepeatedPaths.nth(i)).toHaveText('/home/cma/workspace');
      }

      // 3. Toggle disclosures at every hierarchy level: Status section, Sandbox, Workspace, and Agent Options.
      const workspaceChevron = envTree.getByRole('button', {
        name: 'Collapse /home/cma/workspace, Agent runner sandbox, ID 4455ff',
        exact: true,
      });
      const workspaceRow = envTree.locator(
        '[data-node-id="workspace:wsp_cccc3333333333333333334455ff"]',
      );
      const workspaceRowButton = workspaceRow.locator('button.tree-row__label');
      const workspaceControlsId = await workspaceChevron.getAttribute('aria-controls');
      expect(workspaceControlsId).toBeTruthy();
      await expect(workspaceRowButton).toHaveAttribute('aria-controls', workspaceControlsId!);
      await expect(workspaceChevron).toHaveAttribute('aria-expanded', 'true');
      await expect(workspaceRowButton).toHaveAttribute('aria-expanded', 'true');

      // Collapse Workspace via chevron
      await workspaceChevron.click();
      const expandWorkspaceChevron = envTree.getByRole('button', {
        name: 'Expand /home/cma/workspace, Agent runner sandbox, ID 4455ff',
        exact: true,
      });
      await expect(expandWorkspaceChevron).toHaveAttribute('aria-expanded', 'false');
      await expect(workspaceRowButton).toHaveAttribute('aria-expanded', 'false');
      expect(
        await page.evaluate(
          (id) => document.getElementById(id)?.hidden ?? null,
          workspaceControlsId!,
        ),
      ).toBe(true);
      await expect(envTree.getByRole('link', { name: /Gamma live task/ })).toHaveCount(0);

      // Re-expand Workspace via the row button itself
      await workspaceRowButton.click();
      await expect(workspaceChevron).toHaveAttribute('aria-expanded', 'true');
      await expect(workspaceRowButton).toHaveAttribute('aria-expanded', 'true');
      expect(
        await page.evaluate(
          (id) => document.getElementById(id)?.hidden ?? null,
          workspaceControlsId!,
        ),
      ).toBe(false);
      await expect(envTree.getByRole('link', { name: /Gamma live task/ })).toBeVisible();

      // Agent Options disclosure (level 3) open + Escape focus return
      const agentOptions = envTree.getByRole('button', {
        name: 'Options for Gamma live task',
        exact: true,
      });
      await expect(agentOptions).toHaveAttribute('aria-expanded', 'false');
      await expect(agentOptions).not.toHaveAttribute('aria-controls');
      await agentOptions.click();
      await expect(agentOptions).toHaveAttribute('aria-expanded', 'true');
      const agentMenu = page.getByRole('menu', { name: 'Actions for Gamma live task' });
      await expect(agentMenu).toBeVisible();
      const agentMenuId = await agentOptions.getAttribute('aria-controls');
      expect(agentMenuId).toBeTruthy();
      await expect(agentMenu).toHaveAttribute('id', agentMenuId!);
      await page.keyboard.press('Escape');
      await expect(agentOptions).toHaveAttribute('aria-expanded', 'false');
      await expect(agentOptions).not.toHaveAttribute('aria-controls');
      await expect(agentOptions.locator('xpath=ancestor::*[@role="treeitem"][1]')).toBeFocused();
      await expect(agentOptions).toHaveAttribute('tabindex', '-1');

      // Nested Sandbox disclosure (level 1)
      const sandboxChevron = envTree.getByRole('button', {
        name: 'Collapse Agent runner sandbox',
        exact: true,
      });
      const sandboxControlsId = await sandboxChevron.getAttribute('aria-controls');
      expect(sandboxControlsId).toBeTruthy();
      await sandboxChevron.click();
      const expandSandboxChevron = envTree.getByRole('button', {
        name: 'Expand Agent runner sandbox',
        exact: true,
      });
      await expect(expandSandboxChevron).toHaveAttribute('aria-expanded', 'false');
      expect(
        await page.evaluate(
          (id) => document.getElementById(id)?.hidden ?? null,
          sandboxControlsId!,
        ),
      ).toBe(true);
      await expect(workspaceRow).toHaveCount(0);
      await expandSandboxChevron.click();
      await expect(sandboxChevron).toHaveAttribute('aria-expanded', 'true');
      await expect(workspaceRow).toBeVisible();

      // Status section disclosure
      const liveSectionButton = envTree.getByRole('button', {
        name: 'Collapse Live sandboxes',
        exact: true,
      });
      const liveSectionControlsId = await liveSectionButton.getAttribute('aria-controls');
      expect(liveSectionControlsId).toBeTruthy();
      await liveSectionButton.click();
      const expandLiveSection = envTree.getByRole('button', {
        name: 'Expand Live sandboxes',
        exact: true,
      });
      await expect(expandLiveSection).toHaveAttribute('aria-expanded', 'false');
      expect(
        await page.evaluate(
          (id) => document.getElementById(id)?.hidden ?? null,
          liveSectionControlsId!,
        ),
      ).toBe(true);
      await expandLiveSection.click();
      await expect(liveSectionButton).toHaveAttribute('aria-expanded', 'true');

      // 4. Keep one Sandbox and one Workspace collapsed across drawer close/reopen + data refresh!
      const alphaSandboxChevron = envTree.getByRole('button', {
        name: 'Collapse New task sandbox, Paused, ID 111111',
        exact: true,
      });
      await alphaSandboxChevron.click();
      await workspaceChevron.click();

      const readsBefore = fixture.reads();
      if (viewport.mobile) {
        await page.getByRole('button', { name: 'Hide navigation', exact: true }).click();
        await expect(
          page.getByRole('button', { name: 'Show navigation', exact: true }),
        ).toBeVisible();
      }

      fixture.bumpRevision();
      await page.evaluate(() => window.dispatchEvent(new Event('focus')));
      await expect.poll(() => fixture.reads()).toBeGreaterThan(readsBefore);

      if (viewport.mobile) {
        await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
      }

      const persistedSandbox = envTree.getByRole('button', {
        name: 'Expand New task sandbox, Paused, ID 111111',
        exact: true,
      });
      const persistedWorkspace = envTree.getByRole('button', {
        name: 'Expand /home/cma/workspace, Agent runner sandbox, ID 4455ff',
        exact: true,
      });
      await expect(persistedSandbox).toHaveAttribute('aria-expanded', 'false');
      await expect(persistedWorkspace).toHaveAttribute('aria-expanded', 'false');

      const postRefreshControls = await inspectDisclosureButtons(envTree);
      for (const control of postRefreshControls) {
        expect(['true', 'false']).toContain(control.ariaExpanded);
        expect(control.ariaControls).toBeTruthy();
        expect(control.hasWhitespaceInControls).toBe(false);
        expect(control.targetExists).toBe(true);
        expect(control.targetHidden).toBe(control.ariaExpanded === 'false');
      }

      expect(
        await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1),
      ).toBe(true);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
    });
  });
}
