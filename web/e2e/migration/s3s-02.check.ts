import { expect, test, type Locator, type Page } from '@playwright/test';
import { LocalStartup } from '../agent-startup-fixtures';

async function chooseStatus(page: Page, sidebar: Locator, picker: string, status: string) {
  await sidebar.getByRole('button', { name: 'Filter', exact: true }).click();
  await sidebar.getByRole('button', { name: picker, exact: true }).click();
  await page.getByRole('option', { name: status, exact: true }).click();
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`Navigation preferences survive reload at ${width}px in ${theme}`, async ({
      page,
      baseURL,
      context,
    }) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );

      async function openNavigation() {
        // Wait for the Agent to finish loading before sending keys to the sidebar.
        await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEditable();
        if (width === 390) {
          await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
        }
        return page.getByRole('complementary', { name: 'Application navigation' });
      }

      await page.goto(`/agents/${boundary.agent.id}`);
      let sidebar = await openNavigation();
      await chooseStatus(page, sidebar, 'Agent status filter', 'Working');
      const environments = sidebar.getByRole('button', { name: 'Environments', exact: true });
      await environments.press('Enter');
      const otherTab = await context.newPage();
      try {
        const writer = new URL('/preference-writer', baseURL).href;
        await otherTab.route(writer, (route) => route.fulfill({ body: 'Preference writer' }));
        await otherTab.goto(writer);
        const key = 'cma:tree:local-owner:collapsed';
        await otherTab.evaluate((name) => localStorage.setItem(name, '["group:active"]'), key);
        await expect(
          sidebar.getByRole('button', { name: 'Expand Active sandboxes', exact: true }),
        ).toBeVisible();
      } finally {
        await otherTab.close();
      }
      await sidebar
        .getByRole('button', { name: 'Expand Active sandboxes', exact: true })
        .press('Enter');
      await sidebar
        .getByRole('button', { name: 'Collapse Active sandboxes', exact: true })
        .press('Enter');
      await chooseStatus(page, sidebar, 'Sandbox status filter', 'Paused');
      await expect(sidebar.getByRole('button', { name: 'Sandbox status filter' })).toContainText(
        'Paused',
      );

      await page.reload();
      sidebar = await openNavigation();
      await expect(sidebar.getByRole('button', { name: 'Tasks', exact: true })).toHaveAttribute(
        'aria-pressed',
        'true',
      );
      const filter = sidebar.getByRole('button', { name: 'Filter', exact: true });
      await expect(filter).toHaveAccessibleDescription('Working');
      await expect(filter).toHaveAttribute('aria-expanded', 'false');
      await filter.press('Enter');
      await expect(filter).toHaveAttribute('aria-expanded', 'true');
      const filters = sidebar.getByRole('group', { name: 'Navigation filters', exact: true });
      await expect(filters.getByRole('button', { name: 'Agent status filter' })).toHaveText(
        'Working',
      );
      await environments.press('Enter');
      await chooseStatus(page, sidebar, 'Sandbox status filter', 'All statuses');
      await expect(
        sidebar.getByRole('button', { name: 'Expand Active sandboxes', exact: true }),
      ).toBeVisible();
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
