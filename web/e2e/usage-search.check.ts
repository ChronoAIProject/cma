import { expect, test } from '@playwright/test';
import { metricRow } from '../src/usage/metrics/fixtures.test-support';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';

const sandboxId = 'sbx_0123456789abcdef0123456789abcdef';
const sandboxName = 'New task sandbox fedcba9876543210fedcba9876543210';

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600]) {
    test(`LOCAL exposes the searchable Sandbox ID at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      metrics.presentationRows = [{ ...metricRow, sandbox_id: sandboxId, name: sandboxName }];
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => {
        localStorage.setItem('cma:appearance', value);
        Object.defineProperty(navigator, 'clipboard', {
          value: {
            writeText: async (text: string) => sessionStorage.setItem('copied-sandbox-id', text),
          },
        });
      }, theme);
      await boundary.route(page, baseURL!);
      await metrics.route(page);
      await metrics.session(page);
      await page.goto('/usage');

      const usage = page.getByRole('dialog', { name: 'Your usage' });
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
      const row = usage.getByRole('row').filter({ hasText: sandboxName });
      await expect(row.getByText('Sandbox ID', { exact: true })).toBeVisible();
      const id = row.getByLabel(`Sandbox ID: ${sandboxId}`, { exact: true });
      await expect(id).toBeVisible();
      await expect(id).toHaveText('sbx_0123456789…89abcdef');
      expect(await id.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(
        true,
      );
      await row.scrollIntoViewIfNeeded();
      await page.screenshot({ path: info.outputPath('sandbox-id.png') });
      await row
        .getByRole('button', { name: `Copy Sandbox ID for ${sandboxName}`, exact: true })
        .click();
      await expect(row.getByRole('status')).toHaveText('Sandbox ID copied');
      const copied = await page.evaluate(() => sessionStorage.getItem('copied-sandbox-id'));
      expect(copied).toBe(sandboxId);

      const search = usage.getByRole('searchbox', { name: 'Sandbox name or ID starts with' });
      for (const value of [sandboxId.slice(0, 12), copied!, 'New task sandbox fedc', 'empty']) {
        await search.fill(value);
        await usage.getByRole('button', { name: 'Apply usage filters' }).click();
        await expect.poll(() => metrics.creates.at(-1)?.input.filters?.search).toBe(value);
        if (value === 'empty') {
          await expect(usage.getByText('No Sandboxes match this selection.')).toBeVisible();
        } else {
          await expect(row).toBeVisible();
        }
      }
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });
  }
}
