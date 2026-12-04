import { expect, test } from '@playwright/test';
import type { UsageMetricQuery } from '@cma/client';
import { setupUsageRedesign } from './redesign-usage.fixture';
import { reportFixture, seriesFixture } from '../src/usage/metrics/fixtures.test-support';

test.use({ timezoneId: 'Asia/Singapore' });

test('LOCAL fixed historical Home PVC disk chart keeps page two and focus through background refresh (#5323)', async ({
  page,
  baseURL,
}) => {
  const { boundary, metrics } = await setupUsageRedesign(page, baseURL!, { measured: true });
  const now = new Date('2026-12-04T00:00:00Z');
  await page.clock.install({ time: now });
  const from = Date.parse('2026-11-25T00:00:00+08:00') / 1000;
  const to = Date.parse('2026-12-01T00:00:00+08:00') / 1000;
  const historical: UsageMetricQuery[] = [];
  let releaseCharts!: () => void;
  const heldCharts = new Promise<void>((resolve) => {
    releaseCharts = resolve;
  });
  let refreshing = false;
  let chartPending = false;
  await page.route('**/api/v1/usage/metrics/reports', async (route) => {
    const input = route.request().postDataJSON() as UsageMetricQuery;
    if (input.from !== from || input.to !== to) return route.fallback();
    historical.push(input);
    const id = `historical-${historical.length}`;
    const base = reportFixture(false, id);
    const query = { ...base.query, from, to, step_seconds: 3600 };
    refreshing = historical.length > 1;
    const report = {
      ...base,
      scope: { principal: 'local-owner', admin: false },
      query: refreshing
        ? {
            filters: Object.fromEntries(Object.entries(query.filters).reverse()),
            step_seconds: 3600,
            to,
            from,
          }
        : query,
      as_of: now.getTime() / 1000 + (refreshing ? 60 : 0),
      effective_range: { from, to },
    };
    metrics.reports.set(id, { ...report, query });
    await route.fulfill({ json: report });
  });
  await page.route('**/api/v1/usage/metrics/reports/historical-*/series?**', async (route) => {
    const url = new URL(route.request().url());
    const metric = url.searchParams.get('metric') as 'cpu' | 'memory' | 'disk';
    const id = url.pathname.split('/').at(-2)!;
    const series = seriesFixture(metric, id);
    if (refreshing) {
      chartPending = true;
      await heldCharts;
    }
    const line = series.lines[0]!;
    await route.fulfill({
      json: {
        ...series,
        lines: [
          {
            ...line,
            points: Array.from({ length: 144 }, (_, index) => ({
              ...line.points[0]!,
              from: from + index * 3600,
              to: from + (index + 1) * 3600,
              mean: refreshing ? 2 * 2 ** 30 : 2 ** 30,
            })),
          },
        ],
      },
    });
  });

  await page.goto('/usage');
  const dialog = page.getByRole('dialog', { name: 'Your usage' });
  await expect(
    dialog.getByRole('button', { name: 'Example environment', exact: true }),
  ).toBeVisible();
  const form = dialog.getByRole('form', { name: 'Usage filters' });
  await form.getByRole('button', { name: 'Usage time range' }).click();
  await page.getByRole('option', { name: 'Custom (up to 30 days)', exact: true }).click();
  await form.getByLabel('Usage range from').fill('2026-11-25T00:00');
  await form.getByLabel('Usage range to').fill('2026-12-01T00:00');
  await form.getByRole('button', { name: 'Apply usage filters' }).click();
  await expect.poll(() => historical.length).toBe(1);
  await dialog.getByRole('button', { name: 'Home PVC disk', exact: true }).click();
  const chart = dialog.getByRole('region', { name: 'Home PVC disk chart', exact: true });
  await chart.getByText('View Home PVC disk chart data', { exact: true }).click();
  const next = chart.getByRole('button', { name: 'Next chart data' });
  await next.click();
  await expect(chart.getByText('Chart data page 2')).toBeVisible();
  await expect(next).toBeFocused();
  const table = await chart
    .getByRole('table', { name: 'Home PVC disk chart data' })
    .elementHandle();

  await page.clock.fastForward(60_001);
  await expect.poll(() => chartPending).toBe(true);
  expect(historical).toHaveLength(2);
  expect(historical[1]).toEqual(historical[0]);
  await expect(dialog.getByText(/^As of .*08:01.*SGT$/)).toBeVisible();
  expect.soft(await table!.evaluate((element) => element.isConnected)).toBe(true);
  await expect.soft(chart.getByText('Chart data page 2')).toBeVisible();
  await expect.soft(next).toBeFocused();
  await expect.soft(dialog.getByText('Loading measured charts…')).toHaveCount(0);

  releaseCharts();
  await expect(chart.getByRole('cell', { name: '2 GiB', exact: true })).toHaveCount(50);
  await expect(chart.getByText('Chart data page 2')).toBeVisible();
  await expect(chart.getByRole('button', { name: 'Previous chart data' })).toBeEnabled();
  await expect.soft(next).toBeFocused();
  expect.soft(await table!.evaluate((element) => element.isConnected)).toBe(true);
  await chart.getByText('View Home PVC disk chart data', { exact: true }).click();
  await chart.getByText('View Home PVC disk chart data', { exact: true }).click();
  await expect(chart.getByText('Chart data page 1')).toBeVisible();
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});
