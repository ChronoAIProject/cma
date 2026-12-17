import { expect, test } from '@playwright/test';
import { LocalStartup, recorded } from './agent-startup-fixtures';

const missingReceipt = recorded<object>(
  'account-deletion.json',
  'account-deletion-status-before-request',
);

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL account deletion scope stays inset at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );
      await boundary.route(page, baseURL!);
      const methods: string[] = [];
      await page.route('**/api/v1/account/deletion', (route) => {
        methods.push(route.request().method());
        return route.fulfill({ status: 404, json: missingReceipt });
      });
      await page.goto('/agent-manager');
      if (width === 390) await page.getByRole('button', { name: 'Show navigation' }).press('Enter');
      await page.getByRole('button', { name: /Account menu for/ }).press('Enter');
      await page.getByRole('menuitem', { name: 'Account deletion', exact: true }).press('Enter');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await expect(
        page.getByRole('heading', { name: 'Account deletion', exact: true }),
      ).toBeFocused();
      const status = page.getByRole('region', { name: 'Request status' });
      await expect(status.getByText(/no account deletion request on record/i)).toBeVisible();

      const scope = page.getByRole('region', { name: 'What account deletion covers' });
      const list = scope.getByRole('list');
      await expect(list.getByRole('listitem')).toHaveCount(3);
      const layout = await list.evaluate((node) => {
        const listStyle = getComputedStyle(node);
        const listRect = node.getBoundingClientRect();
        const paragraphs = node.parentElement!.querySelectorAll('p');
        const preceding = paragraphs[0]!.getBoundingClientRect();
        const following = paragraphs[1]!.getBoundingClientRect();
        const lines = Array.from(node.children, (item) => {
          const range = document.createRange();
          range.selectNodeContents(item);
          return Array.from(range.getClientRects(), (rect) => rect.left);
        });
        return {
          marker: listStyle.listStyleType,
          position: listStyle.listStylePosition,
          inset: Math.min(...lines.flat()) - preceding.left,
          before: listRect.top - preceding.bottom,
          after: following.top - listRect.bottom,
          lines,
        };
      });
      expect(layout.marker).toBe('disc');
      expect(layout.position).toBe('outside');
      expect(layout.inset).toBeGreaterThanOrEqual(20);
      expect(layout.before).toBeGreaterThanOrEqual(12);
      expect(layout.after).toBeGreaterThanOrEqual(12);
      if (width === 390) expect(layout.lines.some((item) => item.length > 1)).toBe(true);
      for (const item of layout.lines) expect(new Set(item).size).toBe(1);
      await scope.screenshot({
        path: info.outputPath('account-deletion-scope.png'),
        animations: 'disabled',
      });
      await page.keyboard.press('Tab');
      await expect(page.getByRole('button', { name: 'Back to CMA' })).toBeFocused();
      expect(methods).toEqual(['GET']);
      expect(boundary.writes).toEqual([]);
    });
  }
}
