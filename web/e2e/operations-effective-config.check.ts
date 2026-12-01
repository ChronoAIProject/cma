import { expect } from '@playwright/test';
import { configSnapshot } from '../src/api-client/tests/effective-config.fixture';
import { LocalStartup } from './agent-startup-fixtures';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { LocalUsageMetrics } from './usage-metrics.fixture';

test('reads available startup configuration and preserves focus through a refusal', async ({
  page,
  baseURL,
}, info) => {
  await new LocalStartup().route(page, baseURL!);
  await new LocalUsageMetrics().session(page, ['configure_platform']);
  await page.route('**/api/v1/admin/effective-config', (route) => route.fulfill({ status: 404 }));
  let refuse = false;
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  const gateway = '/api/event-gateway/v1/admin/effective-config';
  await page.route('**' + gateway, async (route) => {
    expect(route.request().method()).toBe('GET');
    if (!refuse) return route.fulfill({ json: configSnapshot() });
    await pending;
    return route.fulfill({ status: 403, json: { status: 403, detail: 'Refused' } });
  });

  await page.goto('/operations?tab=effective_config');
  const panel = page.getByRole('region', { name: 'Effective configuration' });
  const status = panel.getByRole('status');
  await expect(status).toContainText('Agent Manager startup snapshot is unavailable');
  await expect(
    panel.getByText('Current runtime settings can differ.', { exact: false }),
  ).toBeVisible();

  const picker = panel.getByRole('button', { name: 'Configuration service' });
  await picker.focus();
  await picker.press('Enter');
  await page.getByRole('menuitemradio', { name: 'Event Gateway' }).press('Enter');
  const table = panel.getByRole('table', { name: 'Event Gateway settings' });
  await expect(table.getByText('Standalone override')).toBeVisible();
  await expect(table.getByText('9007199254740993')).toBeVisible();
  await expect(table.getByText('[REDACTED]')).toBeVisible();
  await expect(picker).toBeFocused();
  await page.screenshot({ path: info.outputPath('startup-snapshot.png') });

  refuse = true;
  const refresh = panel.getByRole('button', { name: 'Refresh snapshot' });
  await refresh.focus();
  await refresh.press('Enter');
  await expect(status).toHaveText('Reading Event Gateway startup configuration…');
  await expect(refresh).toHaveAttribute('aria-disabled', 'true');
  await expect(refresh).toBeFocused();
  release();
  await expect(status).toContainText('does not have permission');
  await expect(table).toHaveCount(0);
  await expect(refresh).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  await expect(picker).toBeFocused();
});

test('hides effective configuration from operators without settings capability', async ({
  page,
  baseURL,
}) => {
  const startup = new LocalStartup();
  await startup.route(page, baseURL!);
  await new LocalUsageMetrics().session(page, ['read_activity_log']);
  await page.route('**/api/v1/admin/activity?**', (route) =>
    route.fulfill({ json: { items: [], next: null } }),
  );
  let snapshotRequests = 0;
  page.on('request', (request) => {
    if (new URL(request.url()).pathname.endsWith('/admin/effective-config')) snapshotRequests++;
  });
  await page.goto('/operations?tab=effective_config');
  await expect(page.getByRole('tab', { name: 'Activity', selected: true })).toBeVisible();
  await expect(page.getByRole('tab', { name: 'Effective configuration' })).toHaveCount(0);
  await expect(page.getByText('No records to show in the retained history.')).toBeVisible();
  expect(snapshotRequests).toBe(0);
});
