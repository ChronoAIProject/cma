import { expect, test } from '@playwright/test';
import { LocalStartup } from '../agent-startup-fixtures';
import { LocalUsageMetrics } from '../usage-metrics.fixture';

test('Usage distinguishes an expired report from an empty report', async ({ page, baseURL }) => {
  const startup = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.failure = 410;
  await startup.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ['use_own_sandboxes']);

  await page.goto('/usage');
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  await expect(usage.getByRole('alert')).toBeVisible();
  await expect(usage.getByText('No Sandboxes match this selection.')).toHaveCount(0);
  expect(metrics.reads.filter((url) => url.pathname.endsWith('/reports'))).toHaveLength(1);
  expect(startup.writes).toEqual([]);
});

test('Usage changes the report request when a new range is applied', async ({ page, baseURL }) => {
  const startup = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await startup.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ['use_own_sandboxes']);

  await page.goto('/usage');
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  await expect(usage.getByRole('button', { name: 'Research Sandbox', exact: true })).toBeVisible();
  const before = metrics.creates.length;
  const original = metrics.creates.at(-1)?.input;
  await usage.getByRole('button', { name: 'Usage time range' }).click();
  await page.getByRole('option', { name: 'Last 7 days', exact: true }).click();
  await usage.getByRole('button', { name: 'Apply usage filters' }).click();
  await expect(usage.locator('.usage-metrics')).toHaveAttribute('data-usage-state', 'committed');
  await expect.poll(() => metrics.creates.length).toBeGreaterThan(before);
  expect(metrics.creates.at(-1)?.input).not.toEqual(original);
  expect(metrics.creates.every((request) => !request.admin)).toBe(true);
  expect(startup.writes).toEqual([]);
});
