import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { heldResponse } from './fe-auth-reads.fixture';

for (const { source, width } of [
  { source: 'sidebar', width: 1280 },
  { source: 'sidebar', width: 390 },
  { source: 'header', width: 1280 },
  { source: 'header', width: 390 },
] as const)
  test(`replaces the address of an Agent deleted from the ${source} at ${width}px and focuses the start page`, async ({
    page,
    baseURL,
  }) => {
    if (!baseURL) throw new Error('Missing preview URL');
    const fixture = new LocalStartup();
    const title = 'Deletion fixture';
    const phoneSidebar = source === 'sidebar' && width === 390;
    fixture.agent = { ...fixture.agent, title, status: 'stopped' };
    fixture.workspace = {
      ...fixture.workspace,
      agents: fixture.workspace.agents.map((agent) => ({ ...agent, title, status: 'stopped' })),
    };
    const agentPath = `/agents/${fixture.agent.id}`;
    const homePath = new URL('/agent-manager', baseURL).href;
    const accepted = heldResponse();
    let deletes = 0;
    await page.setViewportSize({ width, height: 844 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await fixture.route(page, baseURL);
    await page.route(`**/api/v1${agentPath}`, async (route) => {
      if (route.request().method() !== 'DELETE') return route.fallback();
      deletes += 1;
      await accepted.ready;
      fixture.agent = {
        ...fixture.agent,
        status: 'deleted',
        worktree: { ...fixture.agent.worktree, status: 'removed' },
      };
      await route.fulfill({ status: 202, body: '' });
    });
    try {
      await page.goto('/agent-manager');
      const navigation = page.getByRole('button', { name: 'Show navigation', exact: true });
      if (width === 390) await navigation.click();
      const row = page.getByRole('treeitem', { name: new RegExp(`^${title},`) });
      await row.press('Enter');
      await expect(page).toHaveURL(new URL(agentPath, baseURL).href);
      if (phoneSidebar) await navigation.click();
      if (source === 'sidebar') {
        await row.getByRole('button', { name: `Options for ${title}` }).click();
        await page.getByRole('menuitem', { name: 'Delete', exact: true }).click();
      } else {
        await page.getByRole('button', { name: 'More Agent actions' }).click();
        await page.getByRole('menuitem', { name: 'Delete task', exact: true }).click();
      }
      const dialog = page.getByRole('dialog', { name: 'Delete Agent', exact: true });
      await dialog.getByRole('checkbox').check();
      await dialog.getByRole('button', { name: 'Delete Agent', exact: true }).click();
      await expect.poll(() => deletes).toBe(1);
      await expect(page).toHaveURL(new URL(agentPath, baseURL).href);
      accepted.release();
      await expect(page).toHaveURL(homePath);
      if (width === 390) await expect(navigation).toBeVisible();
      const main = page.getByRole('main');
      await expect(main.getByRole('heading', { level: 1 }).first()).toBeVisible();
      await expect
        .poll(() =>
          main.evaluate((node) => {
            const active = document.activeElement;
            return Boolean(
              active && node.contains(active) && !active.matches('button, input, textarea'),
            );
          }),
        )
        .toBe(true);
      await page.keyboard.press('Enter');
      expect(fixture.writes).toEqual([]);
      await page.goBack();
      await expect(page).toHaveURL(homePath);
      await page.goto(agentPath);
      await expect(
        page.getByPlaceholder('This Agent was deleted.', { exact: true }),
      ).toBeDisabled();
      await expect(page).toHaveURL(new URL(agentPath, baseURL).href);
    } finally {
      accepted.release();
    }
  });
