import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { seriesFixture } from '../src/usage/metrics/fixtures.test-support';

for (const width of [390, 1280]) {
  test(`LOCAL close allocation calculation by pointer at ${width}px`, async ({
    page,
    baseURL,
  }, info) => {
    const boundary = new LocalStartup();
    const metrics = new LocalUsageMetrics();
    metrics.measuredVisible = true;
    await boundary.route(page, baseURL!);
    await metrics.route(page);
    await metrics.session(page);
    await page.setViewportSize({ width, height: 720 });
    await page.goto('/usage');
    const usage = page.getByRole('dialog', { name: 'Your usage' });
    await usage.getByRole('tab', { name: 'Resource usage' }).click();
    const trigger = usage.getByRole('button', { name: 'How this is calculated' });
    // Activate in the same frame as the scroll, before the browser delivers its scroll event.
    await trigger.evaluate((button: HTMLButtonElement) => {
      button.scrollIntoView({ block: 'center', behavior: 'instant' });
      button.click();
    });
    const method = page.getByRole('dialog', { name: 'How this is calculated' });
    const close = method.getByRole('button', { name: 'Close calculation' });
    await expect(close).toBeVisible();
    await page.screenshot({
      animations: 'disabled',
      path: info.outputPath(`calculation-${width}.png`),
    });
    await close.click();
    await expect(method).toBeHidden();
    await expect(trigger).toBeFocused();
    await trigger.click();
    await close.click();
    await expect(method).toBeHidden();
    await expect(trigger).toBeFocused();
    await expect(usage).toBeVisible();
    expect(boundary.writes).toEqual([]);
    expect(boundary.errors).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
  });
}

for (const state of ['disabled', 'missing', 'partial', 'unavailable', 'settled'] as const) {
  test(`LOCAL TC-105 ${state}: usage preserves the distinction between allocation and measurements`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    const metrics = new LocalUsageMetrics();
    metrics.measuredVisible = state !== 'disabled';
    await boundary.route(page, baseURL!);
    await metrics.route(page);
    await metrics.session(page);
    let chartRequests = 0;
    let unavailable = state === 'unavailable';
    await page.route('**/api/v1/usage/metrics/reports/*/series?*', async (route) => {
      const url = new URL(route.request().url());
      const metric = url.searchParams.get('metric');
      expect(metric).toBe('cpu');
      expect(route.request().method()).toBe('GET');
      chartRequests++;
      if (unavailable) {
        await route.fulfill({
          status: 503,
          json: { status: 503, title: 'Usage unavailable', code: 'usage_unavailable' },
        });
        return;
      }
      const reportId = url.pathname.split('/').at(-2);
      const series = seriesFixture('cpu', reportId);
      const line = series.lines[0]!;
      const [observed, missing] = line.points;
      const settled = {
        ...observed!,
        covered_seconds: observed!.expected_seconds,
        reason: null,
        excluded_count: 0,
      };
      const points =
        state === 'missing' ? [missing!] : state === 'partial' ? line.points : [settled];
      await route.fulfill({ json: { ...series, lines: [{ ...line, points }] } });
    });

    await page.goto('/usage');
    const dialog = page.getByRole('dialog', { name: 'Your usage' });
    await dialog.getByRole('tab', { name: 'Resource usage' }).click();
    const allocated = dialog.getByRole('region', { name: 'Allocated resource-hours' });
    await expect(dialog.getByText('Usage only, not a bill', { exact: true })).toBeVisible();
    await expect(
      allocated.getByRole('term').filter({ hasText: 'Disk (GiB-hours)' }).locator('+ dd'),
    ).toHaveText('480');
    const trigger = allocated.getByRole('button', { name: 'How this is calculated' });
    await trigger.evaluate((button) =>
      button.scrollIntoView({ block: 'center', behavior: 'instant' }),
    );
    await trigger.hover();
    await trigger.press('Enter');
    const method = page.getByRole('dialog', { name: 'How this is calculated' });
    await expect(method).toContainText(
      'Resource-hours equal reserved capacity multiplied by time.',
    );
    await method.getByRole('button', { name: 'Close calculation' }).press('Enter');
    await expect(method).toBeHidden();
    if (state === 'disabled') {
      await expect(dialog.getByRole('region', { name: 'Measured resource charts' })).toHaveCount(0);
      expect(chartRequests).toBe(0);
    } else {
      await dialog.getByRole('button', { name: 'CPU', exact: true }).click();
      const charts = dialog.getByRole('region', { name: 'Measured resource charts' });
      if (state === 'unavailable') {
        await expect(charts.getByRole('alert')).toBeVisible({ timeout: 15_000 });
        await expect(charts.getByRole('region', { name: 'CPU chart' })).toHaveCount(0);
        unavailable = false;
        await charts.getByRole('button', { name: 'Retry usage', exact: true }).click();
      }
      const chart = charts.getByRole('region', { name: 'CPU chart' });
      await expect(
        chart.getByText(
          'Source: Fixture runtime measurements. Gaps indicate unavailable measurements.',
        ),
      ).toBeVisible();
      await expect(charts.getByRole('alert')).toHaveCount(0);
      await chart.getByText('View CPU chart data', { exact: true }).click();
      const table = chart.getByRole('table', { name: 'CPU chart data' });
      if (state === 'missing') {
        await expect(
          chart.getByText('No measured samples in this range.', { exact: true }),
        ).toBeVisible();
        await expect(table.getByRole('cell', { name: '0 cores', exact: true })).toHaveCount(0);
      } else {
        await expect(table.getByRole('cell', { name: '0.5 cores', exact: true })).toBeVisible();
      }
      if (state === 'missing' || state === 'partial') {
        await expect(table.getByRole('cell', { name: /no measurement/ })).toBeVisible();
      } else {
        await expect(table.getByRole('cell', { name: 'Observed; 0 excluded' })).toBeVisible();
      }
    }
    expect(
      metrics.reads.every((url) => url.origin === baseURL && !url.pathname.includes('/admin/')),
    ).toBe(true);
    expect(boundary.writes).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}
