import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

const states = ['empty', 'few', 'pages', 'filtered', 'loading', 'failed'] as const;
const rows = [
  {
    agent_id: 'agt_shared_a_release',
    title: 'Review release notes',
    status: 'working',
    task_status: 'working',
  },
  {
    agent_id: 'agt_shared_b_onboarding',
    title: 'Update the onboarding guide',
    status: 'ready',
    task_status: 'completed',
  },
].map((row) => ({
  ...row,
  created_at: localTime,
  updated_at: localTime,
  creation_origin: 'manual',
}));

for (const [width, height, theme] of [
  [1440, 900, 'light'],
  [1440, 900, 'dark'],
  [390, 844, 'light'],
] as const) {
  for (const state of states) {
    test(`LOCAL scoped sidebar ${width}-${theme} ${state}`, async ({ page, baseURL }, info) => {
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );
      const fixture = new LocalStartup();
      await fixture.route(page, baseURL!);
      let recover = false;
      let release: () => void = () => {};
      const held = new Promise<void>((resolve) => {
        release = resolve;
      });
      await page.route('**/api/v1/agents/provenance?*', async (route) => {
        const query = new URL(route.request().url()).searchParams;
        if (state === 'loading') await held;
        if (state === 'failed' && !recover)
          return route.fulfill({ status: 503, json: { code: 'unavailable' } });
        const empty = state === 'empty' || query.get('task_status') === 'failed';
        return route.fulfill({
          json: {
            items: empty ? [] : rows,
            ...(state === 'pages' && !query.has('cursor') ? { next: 'second-page' } : {}),
          },
        });
      });
      for (const row of rows) {
        await page.route(`**/api/v1/agents/${row.agent_id}`, (route) =>
          route.fulfill({
            json: { ...fixture.agent, id: row.agent_id, title: row.title, access: 'shared' },
          }),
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
      }
      await page.goto('/shared/agents');
      if (width === 390)
        await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
      const sidebar = page.getByRole('complementary', { name: 'Application navigation' });
      const list = sidebar.locator('.scoped-navigation__tree');
      const personal = sidebar.getByRole('button', { name: 'Back to Personal' });
      const refresh = list.getByRole('button', { name: 'Refresh Agents' });
      const pages = list.getByRole('group', { name: 'Task pages' });
      await expect(personal).toBeVisible();
      await expect(list.getByRole('link', { name: 'View all shared tasks' })).toHaveAttribute(
        'href',
        '/shared/agents',
      );
      await expect(refresh).toHaveText('');
      await expect(refresh).toHaveCSS('border-top-width', '0px');
      if (state === 'filtered') {
        const filter = sidebar.getByRole('button', { name: 'Filter', exact: true });
        await filter.click();
        await sidebar.getByRole('button', { name: 'Agent status filter' }).click();
        await page.getByRole('option', { name: 'Failed', exact: true }).click();
        await filter.click();
        await expect(list.getByText('No matching tasks', { exact: true })).toBeVisible();
      } else if (state === 'loading') {
        await expect(list.getByRole('status', { name: 'Loading tasks' })).toHaveCount(1);
      } else if (state === 'failed') {
        await expect(list.getByRole('alert')).toHaveText('Couldn’t load tasks');
      } else if (state === 'empty') {
        await expect(list.getByText('No shared tasks', { exact: true })).toBeVisible();
      } else {
        await expect(list.getByRole('treeitem', { name: /^Review release notes/ })).toBeVisible();
        await expect(list.getByRole('tree', { name: 'Shared Agents' })).not.toHaveAttribute(
          'aria-busy',
          'true',
        );
      }
      if (state === 'pages') {
        await expect(pages.getByRole('button', { name: 'Previous Agents' })).toBeDisabled();
        await expect(pages.getByRole('button', { name: 'Next Agents' })).toBeEnabled();
      } else await expect(pages).toHaveCount(0);
      await page.evaluate(() => document.fonts.ready);
      await page.mouse.move(width - 1, height - 1);
      await page.screenshot({
        path: info.outputPath(`sidebar-${width}-${theme}-${state}.png`),
        fullPage: true,
        animations: 'disabled',
      });
      if (state === 'loading') release();
      if (state === 'failed') {
        recover = true;
        await refresh.click();
        await expect(list.getByRole('treeitem', { name: /^Review release notes/ })).toBeVisible();
      }
      if (state === 'filtered') {
        await personal.press('Enter');
        await expect(sidebar.getByRole('button', { name: 'Tasks', exact: true })).toBeFocused();
      }
    });
  }
}
