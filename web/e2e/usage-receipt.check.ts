import { readFile } from 'node:fs/promises';
import { expect, test, type Page, type Route } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { metricRow, reportFixture } from '../src/usage/metrics/fixtures.test-support';
import {
  correctedView,
  originalEvidence,
  sandbox,
  periodStart,
} from '../src/usage/metrics/receipt.test-support';

async function openReceipt(
  page: Page,
  baseURL: string,
  theme: 'light' | 'dark',
  width: number,
  holdRevision: '1' | '2',
) {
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
  const previous = {
    ...view,
    receipt: { ...view.receipt, ...originalEvidence, revision: 1, correction_of: null },
  };
  await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
  await boundary.route(page, baseURL);
  await metrics.route(page);
  await metrics.session(page);
  const requests: (string | null)[] = [];
  const heldReads: Route[] = [];
  await page.route(`**/api/v1/usage/metrics/receipts/sandboxes/${sandbox}?*`, (route) => {
    expect(route.request().method()).toBe('GET');
    const revision = new URL(route.request().url()).searchParams.get('revision');
    requests.push(revision);
    if (revision === holdRevision && heldReads.length === 0) {
      heldReads.push(route);
      return;
    }
    return route.fulfill({ json: revision === '1' ? previous : view });
  });

  await page.goto('/usage');
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  await usage.getByRole('button', { name: 'Research Sandbox', exact: true }).click();
  const receipt = usage.getByRole('region', { name: 'Usage receipt' });
  expect(requests).toHaveLength(0);
  await receipt.getByRole('button', { name: 'Usage receipt', exact: true }).focus();
  await page.keyboard.press('Enter');
  await expect(receipt.getByText('Revision 2 · Corrected')).toBeVisible();
  await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
  return { boundary, receipt, view, previous, requests, heldReads };
}

test('LOCAL editing the receipt time without submitting preserves the current download', async ({
  page,
  baseURL,
}) => {
  const { boundary, receipt, view, requests, heldReads } = await openReceipt(
    page,
    baseURL!,
    'light',
    1600,
    '2',
  );
  const button = receipt.getByRole('button', { name: 'Download usage receipt JSON' });
  await button.focus();
  await page.keyboard.press('Enter');
  await expect.poll(() => heldReads.length).toBe(1);
  await receipt.getByLabel('Time within period (local time)').fill('2026-09-05T12:34:56');
  await expect(button).toHaveAttribute('aria-disabled', 'true');
  const saved = page.waitForEvent('download');
  await heldReads[0]!.fulfill({ json: view });
  expect(JSON.parse(await readFile(await (await saved).path(), 'utf8'))).toEqual(view);
  await expect(receipt.getByRole('alert')).toHaveCount(0);
  expect(requests).toEqual([null, '2']);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600]) {
    test(`LOCAL keyboard download retains focus through failure and retry in ${theme} at ${width}px`, async ({
      page,
      baseURL,
    }) => {
      const { boundary, receipt, view, requests, heldReads } = await openReceipt(
        page,
        baseURL!,
        theme,
        width,
        '2',
      );
      const cpu = receipt.getByText('CPU time (core-seconds)');
      await cpu.click();
      await expect(receipt.getByText(/Measured 0 · Allocation cap/)).toBeVisible();
      await expect(receipt.getByText(/Estimated 1\/3/)).toBeVisible();
      await expect(receipt.getByText(/Pending · Quantity unavailable/)).toBeVisible();
      expect(
        await receipt.evaluate((node) => node.scrollWidth - node.clientWidth),
      ).toBeLessThanOrEqual(1);

      const downloads: string[] = [];
      page.on('download', (download) => downloads.push(download.suggestedFilename()));
      const downloadButton = receipt.getByRole('button', { name: 'Download usage receipt JSON' });
      await downloadButton.focus();
      await page.keyboard.press('Enter');
      await expect.poll(() => heldReads.length).toBe(1);
      await expect(
        receipt.getByRole('button', {
          name: /^(Preparing usage receipt…|Download usage receipt JSON)$/,
        }),
      ).toBeFocused();
      await expect(downloadButton).toHaveAttribute('aria-disabled', 'true');
      await expect(receipt.getByRole('status')).toHaveText('Preparing usage receipt…');
      await page.keyboard.press('Enter');
      expect(requests).toEqual([null, '2']);
      await heldReads[0]!.fulfill({
        status: 403,
        json: { status: 403, title: 'Forbidden', code: 'forbidden' },
      });

      await expect(receipt.getByRole('alert')).toContainText('could not be downloaded');
      expect(downloads).toEqual([]);
      await expect(downloadButton).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(cpu).toBeFocused();
      await page.keyboard.press('Shift+Tab');
      await expect(downloadButton).toBeFocused();

      const downloaded = page.waitForEvent('download');
      await page.keyboard.press('Enter');
      const download = await downloaded;
      await expect(downloadButton).toBeFocused();
      await expect(receipt.getByRole('alert')).toHaveCount(0);
      expect(download.suggestedFilename()).toBe(
        `cma-usage-receipt-${view.receipt.from_ms}-r2.json`,
      );
      expect(JSON.parse(await readFile(await download.path(), 'utf8'))).toEqual(view);
      expect(requests).toEqual([null, '2', '2']);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });

    test(`LOCAL previous revision keeps keyboard focus within the receipt in ${theme} at ${width}px`, async ({
      page,
      baseURL,
    }) => {
      const { receipt, previous, requests, heldReads } = await openReceipt(
        page,
        baseURL!,
        theme,
        width,
        '1',
      );
      await receipt.getByRole('button', { name: 'View previous revision' }).focus();
      await page.keyboard.press('Enter');
      await expect.poll(() => heldReads.length).toBe(1);
      await expect(receipt.locator(':focus')).toHaveCount(1);
      await heldReads[0]!.fulfill({ json: previous });
      const heading = receipt.getByRole('heading', { name: 'Revision 1', exact: true });
      await expect(heading).toBeFocused();
      await expect(heading).toHaveAttribute('aria-live', 'polite');
      await page.keyboard.press('Tab');
      await expect(
        receipt.getByRole('button', { name: 'Download usage receipt JSON' }),
      ).toBeFocused();
      expect(requests).toEqual([null, '1']);
    });
  }
}
