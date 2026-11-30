import { readFile } from 'node:fs/promises';
import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { metricRow, reportFixture } from '../src/usage/metrics/fixtures.test-support';
import { correctedView, sandbox, periodStart } from '../src/usage/metrics/receipt.test-support';

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600]) {
    test(`LOCAL usage receipt and export agree in ${theme} at ${width}px`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      metrics.presentationRows = [{ ...metricRow, sandbox_id: sandbox }];
      const end = Number(reportFixture().effective_range.to) * 1000;
      const delta = end - correctedView.receipt.to_ms;
      const longCap = { numerator: '1'.repeat(120), denominator: '1' };
      const view = {
        ...correctedView,
        receipt: {
          ...correctedView.receipt,
          from_ms: periodStart + delta,
          to_ms: end,
          source_cutoff_ms: correctedView.receipt.source_cutoff_ms + delta,
          metrics: correctedView.receipt.metrics.map((metric) => ({
            ...metric,
            intervals: metric.intervals.map((row) => ({
              ...row,
              from_ms: row.from_ms + delta,
              to_ms: row.to_ms + delta,
              allocation_cap: longCap,
            })),
          })),
        },
      };
      await page.setViewportSize({ width, height: 1000 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await boundary.route(page, baseURL!);
      await metrics.route(page);
      await metrics.session(page);
      const requests: URLSearchParams[] = [];
      await page.route(`**/api/v1/usage/metrics/receipts/sandboxes/${sandbox}?*`, (route) => {
        expect(route.request().method()).toBe('GET');
        requests.push(new URL(route.request().url()).searchParams);
        return route.fulfill({ json: view });
      });

      await page.goto('/usage');
      const usage = page.getByRole('dialog', { name: 'Your usage' });
      await usage.getByRole('button', { name: 'Research Sandbox', exact: true }).click();
      const receipt = usage.getByRole('region', { name: 'Usage receipt' });
      expect(requests).toHaveLength(0);
      await receipt.getByRole('button', { name: 'Usage receipt', exact: true }).focus();
      await page.keyboard.press('Enter');
      await expect(receipt.getByText('Revision 2 · Corrected')).toBeVisible();
      await receipt.getByText('CPU time (core-seconds)').click();
      await expect(receipt.getByText(/Measured 0 · Allocation cap/)).toBeVisible();
      await expect(receipt.getByText(/Estimated 1\/3/)).toBeVisible();
      await expect(receipt.getByText(/Pending · Quantity unavailable/)).toBeVisible();
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
      expect(
        await receipt.evaluate((node) => node.scrollWidth - node.clientWidth),
      ).toBeLessThanOrEqual(1);

      const downloaded = page.waitForEvent('download');
      await receipt.getByRole('button', { name: 'Download usage receipt JSON' }).click();
      const download = await downloaded;
      expect(download.suggestedFilename()).toBe(
        `cma-usage-receipt-${view.receipt.from_ms}-r2.json`,
      );
      expect(JSON.parse(await readFile(await download.path(), 'utf8'))).toEqual(view);
      expect(requests.map((query) => query.get('revision'))).toEqual([null, '2']);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });
  }
}
