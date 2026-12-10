import { expect, test, type Locator, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { environments, noEffects, resourceRow } from './resource-lifecycle.fixture';

async function openTree(page: Page, baseURL: string, paused = false) {
  const boundary = new LocalStartup();
  // A second directory both keeps the ready Workspace explicit and supplies the failed link.
  const failedWorkspace = {
    ...boundary.workspace,
    id: 'wks_failed',
    name: 'Failed workspace',
    path: '/home/cma/failed',
    status: 'failed' as const,
    agents: [],
    worktrees: [],
    agent_count: 0,
    worktree_count: 0,
  };
  boundary.sandbox = {
    ...boundary.sandbox,
    status: paused ? 'paused' : 'active',
    lifecycle: { pause: { allowed: !paused }, revive: { allowed: paused } },
    workspaces: paused ? [boundary.workspace] : [boundary.workspace, failedWorkspace],
  };
  await boundary.route(page, baseURL);
  await page.route(`**/api/v1/workspaces/${failedWorkspace.id}`, (route) =>
    route.fulfill({ json: failedWorkspace }),
  );
  await page.route(`**/api/v1/workspaces/${failedWorkspace.id}/worktrees`, (route) =>
    route.fulfill({ json: { items: [] } }),
  );
  await page.route(`**/api/v1/resource-access/workspace/${failedWorkspace.id}`, (route) =>
    route.fulfill({
      json: {
        capabilities: ['view_details'],
        owner: { kind: 'person', is_current_person: true },
        revalidate_at: null,
        policy_revision: 1,
      },
    }),
  );

  await page.goto('/agent-manager');
  await environments(page);
  const group = page.getByRole('button', {
    name: paused
      ? /^(Expand|Collapse) Paused sandboxes$/
      : /^(Expand|Collapse) Needs attention sandboxes$/,
  });
  await expect(group).toBeVisible();
  if ((await group.getAttribute('aria-expanded')) === 'false') await group.press('Enter');
  return {
    boundary,
    group,
    sandbox: resourceRow(page, 'sandbox', boundary.sandbox.id),
    workspace: resourceRow(page, 'workspace', boundary.workspace.id),
    failed: resourceRow(page, 'workspace', failedWorkspace.id),
    failedWorkspace,
    agent: resourceRow(page, 'agent', boundary.agent.id),
  };
}

async function expandWithKeyboard(row: Locator) {
  await expect(row).toHaveAttribute('aria-expanded', /^(true|false)$/);
  if ((await row.getAttribute('aria-expanded')) === 'false') await row.press('ArrowRight');
  await expect(row).toHaveAttribute('aria-expanded', 'true');
}

for (const width of [390, 1440]) {
  const viewport = { width, height: width === 390 ? 844 : 900 };

  test.describe(`Environment tree geometry at ${width}px`, () => {
    test.use({ viewport });

    test('keeps the Sandbox and child targets stationary on focus and hover', async ({
      page,
      baseURL,
    }) => {
      const { boundary, group, sandbox, workspace } = await openTree(page, baseURL!);
      await expandWithKeyboard(sandbox);
      const options = sandbox.getByRole('button', { name: /^Options for / });
      const pause = sandbox.getByRole('button', { name: /^Pause / });
      const geometry = () =>
        Promise.all([sandbox.boundingBox(), options.boundingBox(), workspace.boundingBox()]);

      await page.mouse.move(0, 0);
      await group.focus();
      await expect(pause).toBeHidden();
      const rest = await geometry();
      expect(rest).not.toContain(null);

      await sandbox.focus();
      await expect(pause).toBeVisible();
      expect.soft(await geometry(), 'Sandbox focus preserves geometry').toEqual(rest);
      const quickBox = (await pause.boundingBox())!;
      const optionsBox = (await options.boundingBox())!;
      expect
        .soft(quickBox.y + quickBox.height / 2, 'Quick actions share the Options grid row')
        .toBe(optionsBox.y + optionsBox.height / 2);

      await group.focus();
      await sandbox.hover();
      await expect(pause).toBeVisible();
      expect.soft(await geometry(), 'Sandbox hover preserves geometry').toEqual(rest);
      noEffects(boundary);
    });
  });

  for (const input of ['pointer', 'keyboard'] as const) {
    test.describe(`Environment tree at ${width}px by ${input}`, () => {
      test.use({ viewport });

      async function activate(control: Locator, key = 'Enter', keyboardTarget = control) {
        await expect(control).toBeVisible();
        if (input === 'pointer') await control.click({ timeout: 3_000 });
        else await keyboardTarget.press(key);
      }

      for (const kind of ['sandbox', 'failed', 'agent'] as const) {
        const label = { sandbox: 'Sandbox', failed: 'Failed Workspace', agent: 'Agent' }[kind];
        test(`${label} row link navigates`, async ({ page, baseURL }) => {
          const tree = await openTree(page, baseURL!);
          if (kind !== 'sandbox') await expandWithKeyboard(tree.sandbox);
          if (kind === 'agent') await expandWithKeyboard(tree.workspace);
          const row = tree[kind];
          const link = row.getByRole('link');
          const destination = {
            sandbox: `/sandboxes/${tree.boundary.sandbox.id}`,
            failed: `/workspaces/${tree.failedWorkspace.id}`,
            agent: `/agents/${tree.boundary.agent.id}`,
          }[kind];
          await expect(link).toHaveAttribute('href', destination);
          await activate(link, 'Enter', row);
          await expect(page).toHaveURL(destination);
          noEffects(tree.boundary);
        });
      }

      for (const kind of ['sandbox', 'workspace', 'failed', 'agent'] as const) {
        const label = {
          sandbox: 'Sandbox',
          workspace: 'Ready Workspace',
          failed: 'Failed Workspace',
          agent: 'Agent',
        }[kind];
        test(`${label} Options opens its menu`, async ({ page, baseURL }) => {
          const tree = await openTree(page, baseURL!);
          if (kind !== 'sandbox') await expandWithKeyboard(tree.sandbox);
          if (kind === 'agent') await expandWithKeyboard(tree.workspace);
          const row = tree[kind];
          const options = row.getByRole('button', { name: /^Options for / });
          await expect(options).toHaveAttribute('aria-expanded', 'false');
          await activate(options);
          const menu = page.getByRole('menu', { name: /^Actions for / });
          await expect(options).toHaveAttribute('aria-expanded', 'true');
          await expect(menu).toBeVisible();
          if (input === 'keyboard') {
            await page.keyboard.press('Escape');
            await expect(menu).toBeHidden();
            await row.press('Shift+F10');
            await expect(menu).toBeVisible();
          }
          noEffects(tree.boundary);
        });
      }

      for (const action of ['Expand', 'Collapse'] as const) {
        const expanding = action === 'Expand';
        test(`${action} Environment status group`, async ({ page, baseURL }) => {
          const { boundary, group, sandbox } = await openTree(page, baseURL!);
          if (expanding) await group.press('Enter');
          await expect(group).toHaveAttribute('aria-expanded', String(!expanding));
          await activate(group);
          await expect(group).toHaveAttribute('aria-expanded', String(expanding));
          if (expanding) await expect(sandbox).toBeVisible();
          else await expect(sandbox).toBeHidden();
          noEffects(boundary);
        });

        for (const kind of ['sandbox', 'workspace'] as const) {
          test(`${action} ${kind} with its disclosure`, async ({ page, baseURL }) => {
            const tree = await openTree(page, baseURL!);
            if (kind === 'workspace') await expandWithKeyboard(tree.sandbox);
            const row = tree[kind];
            const child = kind === 'sandbox' ? tree.workspace : tree.agent;
            if (expanding && kind === 'workspace') await row.press('ArrowLeft');
            if (!expanding) await expandWithKeyboard(row);
            await expect(row).toHaveAttribute('aria-expanded', String(!expanding));
            await activate(
              row.getByRole('button', { name: new RegExp(`^${action} `) }),
              expanding ? 'ArrowRight' : 'ArrowLeft',
              row,
            );
            await expect(row).toHaveAttribute('aria-expanded', String(expanding));
            if (expanding) await expect(child).toBeVisible();
            else await expect(child).toBeHidden();
            noEffects(tree.boundary);
          });
        }

        test(`${action} ready Workspace with its row label`, async ({ page, baseURL }) => {
          const { boundary, sandbox, workspace, agent } = await openTree(page, baseURL!);
          await expandWithKeyboard(sandbox);
          if (expanding) {
            await workspace.press('ArrowLeft');
            await sandbox.focus();
          }
          await expect(workspace).toHaveAttribute('aria-expanded', String(!expanding));
          const label = workspace.getByRole('button', {
            name: boundary.workspace.path,
            exact: true,
          });
          await activate(label, 'Enter', workspace);
          await expect(workspace).toHaveAttribute('aria-expanded', String(expanding));
          if (expanding) await expect(agent).toBeVisible();
          else await expect(agent).toBeHidden();
          noEffects(boundary);
        });
      }

      for (const action of ['Pause', 'Resume', 'Delete'] as const) {
        test(`Sandbox inline ${action} action`, async ({ page, baseURL }) => {
          const { boundary, sandbox } = await openTree(page, baseURL!, action === 'Resume');
          if (input === 'pointer') await sandbox.hover();
          else await sandbox.focus();
          const button = sandbox.getByRole('button', {
            name: `${action} ${boundary.sandbox.name}`,
            exact: true,
          });
          if (action === 'Delete') {
            await activate(button);
            await expect(
              page.getByRole('dialog', { name: 'Delete Sandbox', exact: true }),
            ).toBeVisible();
          } else {
            const operation = action === 'Pause' ? 'pause' : 'revive';
            const endpoint = `/api/v1/sandboxes/${boundary.sandbox.id}/${operation}`;
            const commands: string[] = [];
            await page.route(`**${endpoint}`, (route) => {
              commands.push(route.request().method());
              return route.fulfill({
                status: 202,
                json: { ...boundary.sandbox, status: action === 'Pause' ? 'pausing' : 'reviving' },
              });
            });
            await activate(button);
            await expect.poll(() => commands).toEqual(['POST']);
          }
          noEffects(boundary);
        });
      }
    });
  }
}
