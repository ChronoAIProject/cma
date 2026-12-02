import { expect, test } from '@playwright/test';
import { LocalStartup } from '../agent-startup-fixtures';
import { activityPageOne, activityPageTwo } from '../operations-activity-sandbox-a11y.fixture';
import { LocalUsageMetrics } from '../usage-metrics.fixture';
import { configSnapshot } from '../../src/api-client/tests/effective-config.fixture';

test('Operations resets Activity pagination when filters change', async ({ page, baseURL }) => {
  await new LocalStartup().route(page, baseURL!);
  await new LocalUsageMetrics().session(page, ['read_activity_log']);
  const reads: URLSearchParams[] = [];
  await page.route('**/api/v1/admin/activity?**', (route) => {
    const params = new URL(route.request().url()).searchParams;
    reads.push(params);
    return route.fulfill({
      json: {
        items: params.has('cursor') ? activityPageTwo : activityPageOne,
        next: params.has('cursor') ? null : 'second-page',
      },
    });
  });

  await page.goto('/operations?tab=activity');
  const activity = page.getByRole('region', { name: 'Operator activity' });
  await expect(activity.getByRole('cell', { name: 'req-a11y-1' })).toBeVisible();
  await activity.getByRole('button', { name: 'Next page' }).click();
  await expect(activity.getByRole('cell', { name: 'req-a11y-3' })).toBeVisible();
  await activity.getByLabel('Recorded from (SGT)').fill('2026-05-01T08:30');
  await activity.getByRole('button', { name: 'Apply filters' }).click();
  await expect(activity.getByRole('cell', { name: 'req-a11y-1' })).toBeVisible();
  expect(reads.some((params) => params.get('cursor') === 'second-page')).toBe(true);
  expect(reads.at(-1)?.has('cursor')).toBe(false);
});

test('Operations withdraws startup settings after a refused refresh', async ({ page, baseURL }) => {
  await new LocalStartup().route(page, baseURL!);
  await new LocalUsageMetrics().session(page, ['configure_platform']);
  let requests = 0;
  await page.route('**/api/v1/admin/effective-config', (route) => {
    requests += 1;
    return requests === 1
      ? route.fulfill({ json: configSnapshot('agent-manager') })
      : route.fulfill({ status: 403, json: { status: 403, detail: 'Refused' } });
  });

  await page.goto('/operations?tab=effective_config');
  const panel = page.getByRole('region', { name: 'Effective configuration' });
  const table = panel.getByRole('table', { name: 'Agent Manager settings' });
  await expect(table).toBeVisible();
  const refresh = panel.getByRole('button', { name: 'Refresh snapshot' });
  await refresh.press('Enter');
  await expect(panel.getByRole('status')).toContainText('does not have permission');
  await expect(table).toHaveCount(0);
  await expect(refresh).toBeFocused();
  expect(requests).toBe(2);
});

test('Operations Usage reads the next Sandbox page for the same report', async ({
  page,
  baseURL,
}) => {
  const usage = new LocalUsageMetrics();
  await new LocalStartup().route(page, baseURL!);
  await usage.session(page, ['use_own_sandboxes', 'read_all_sandboxes']);
  await usage.route(page);

  await page.goto('/operations?tab=usage&range=7d');
  await expect(page.getByRole('button', { name: 'Research Sandbox', exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Next usage page' }).click();
  await expect(
    page.getByRole('button', { name: 'Second page Sandbox', exact: true }),
  ).toBeVisible();
  expect(usage.creates).toHaveLength(1);
  const reads = usage.reads.filter((url) => url.pathname.endsWith('/sandboxes'));
  expect(reads).toHaveLength(2);
  expect(new Set(reads.map((url) => url.pathname)).size).toBe(1);
  expect(reads.at(1)?.searchParams.get('cursor')).toBeTruthy();
});
