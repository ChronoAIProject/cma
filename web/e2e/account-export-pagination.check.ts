import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

const owner = 'local-owner';
const inventoryPath = '/api/v1/account/privacy-export';
const agents = Array.from({ length: 28 }, (_, index) => {
  const number = index + 1;
  return { id: `agt_${String(number).padStart(2, '0')}`, title: `Example Agent ${number}` };
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL account export retains its conversation at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.route('**/auth/session', (route) =>
        route.fulfill({
          json: {
            authenticated: true,
            subject: owner,
            display_name: 'Local owner',
            privacy_export: true,
          },
        }),
      );
      let releaseContinuation = () => {};
      const continuation = new Promise<void>((resolve) => {
        releaseContinuation = resolve;
      });
      await page.route(
        (url) => url.pathname === inventoryPath,
        async (route) => {
          const cursor = new URL(route.request().url()).searchParams.get('cursor');
          if (cursor !== null) {
            expect(cursor).toBe('agt_20');
            await continuation;
          }
          await route.fulfill({
            json: {
              owner_subject: owner,
              data_class: 'retained_conversation',
              agents: cursor === null ? agents.slice(0, 20) : agents.slice(20),
              next: cursor === null ? 'agt_20' : null,
            },
          });
        },
      );
      const downloads: string[] = [];
      await page.route(
        (url) =>
          url.pathname.startsWith(`${inventoryPath}/agents/`) &&
          url.pathname.endsWith('/transcript'),
        (route) => {
          downloads.push(new URL(route.request().url()).pathname);
          return route.fulfill({
            status: 503,
            contentType: 'application/problem+json',
            json: { code: 'privacy_export_source_unavailable', status: 503, detail: 'Try again.' },
          });
        },
      );
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.goto('/agent-manager');
      if (width === 390)
        await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await page.getByRole('button', { name: /Account menu for/ }).press('Enter');
      await page.getByRole('menuitem', { name: 'Export account data' }).press('Enter');

      const dialog = page.getByRole('dialog', { name: 'Export account data' });
      const select = dialog.getByRole('combobox', { name: 'Agent' });
      const more = dialog.getByRole('button', { name: 'More Agents' });
      await select.selectOption('agt_07');
      await more.press('Enter');
      try {
        await expect(more).toBeFocused();
        await expect(more).toBeDisabled();
        await expect(select.getByRole('option')).toHaveCount(20);
        await expect(select).toHaveValue('agt_07');
      } finally {
        releaseContinuation();
      }
      await expect(select.getByRole('option')).toHaveCount(28);
      await expect(select).toBeFocused();
      await expect(select).toHaveValue('agt_07');
      await expect(more).toHaveCount(0);
      await dialog.getByRole('button', { name: 'Download conversation' }).press('Enter');
      await expect(dialog.getByRole('alert')).toHaveText(/privacy_export_source_unavailable/);
      expect(downloads).toEqual([`${inventoryPath}/agents/agt_07/transcript`]);
      await select.selectOption('agt_28');
      await select.selectOption('agt_07');
      await expect(select).toHaveValue('agt_07');
      expect(boundary.errors).toEqual([]);
    });
  }
}
