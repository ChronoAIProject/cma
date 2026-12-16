import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

const unavailable = 'CMA had a problem on its side. Try again in a moment.';
const title = 'Shared investigation';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark']) {
    test(`LOCAL Shared Agents recover together at ${width}px in ${theme} mode`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );
      let recovering = false;
      const row = {
        agent_id: boundary.agent.id,
        title,
        status: 'ready',
        creation_origin: 'manual',
        created_at: localTime,
        updated_at: localTime,
      };
      await page.route('**/api/v1/agents/provenance?*', (route) => {
        const scope = new URL(route.request().url()).searchParams;
        expect(scope.get('shared')).toBe('true');
        return route.fulfill(
          recovering ? { json: { items: [row] } } : { status: 503, json: { code: 'unavailable' } },
        );
      });
      await page.route(`**/api/v1/agents/${row.agent_id}`, (route) =>
        route.fulfill({ json: { ...boundary.agent, access: 'shared', title } }),
      );
      await page.route(`**/api/v1/resource-access/agent/${row.agent_id}`, (route) =>
        route.fulfill({
          json: {
            owner: { kind: 'person', is_current_person: false },
            capabilities: ['view_details'],
            revalidate_at: null,
            policy_revision: 1,
          },
        }),
      );
      await page.goto('/shared/agents');
      await expect(page.locator('body')).toHaveCSS('color-scheme', theme);
      const inventory = page.getByRole('region', { name: 'Shared tasks', exact: true });
      const sidebar = page.locator('.scoped-navigation__tree');
      const openNavigation = page.getByRole('button', { name: 'Show navigation', exact: true });
      const closeNavigation = page.getByRole('button', { name: 'Hide navigation', exact: true });
      await expect(inventory.getByRole('alert')).toContainText('Couldn’t load tasks');
      if (width === 390) await openNavigation.click();
      await expect(sidebar.getByRole('alert')).toHaveText('Couldn’t load tasks');
      await page.screenshot({ path: info.outputPath('sidebar-error.png'), animations: 'disabled' });

      recovering = true;
      await sidebar.getByRole('button', { name: 'Refresh Agents' }).click();
      await expect(sidebar.getByRole('treeitem', { name: new RegExp(title) })).toBeVisible();
      await expect(sidebar.getByRole('alert')).toHaveCount(0);
      await page.screenshot({
        path: info.outputPath('sidebar-recovered.png'),
        animations: 'disabled',
      });
      if (width === 390) await closeNavigation.click();
      await expect(inventory.getByRole('link', { name: title })).toBeVisible();
      await expect(inventory.getByRole('alert')).toHaveCount(0);
      await page.screenshot({
        path: info.outputPath('inventory-recovered.png'),
        animations: 'disabled',
      });
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
