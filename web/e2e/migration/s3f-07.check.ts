import { expect, test } from '@playwright/test';
import type { ReplaceSettingsRequest } from '../../src/api-client/admin/settings';
import { LocalStartup } from '../agent-startup-fixtures';
import { initialStoredSettings } from '../operations-a11y-copy.fixture';
import { LocalUsageMetrics } from '../usage-metrics.fixture';

test('Platform Settings retains a draft after a revision conflict', async ({ page, baseURL }) => {
  await new LocalStartup().route(page, baseURL!);
  const metrics = new LocalUsageMetrics();
  await metrics.route(page);
  await metrics.session(page, ['configure_platform']);
  let stored = initialStoredSettings();
  const writes: ReplaceSettingsRequest[] = [];
  const originalRevision = stored.revision;
  await page.route('**/api/v1/admin/settings', async (route) => {
    if (route.request().method() === 'PUT') {
      const body = route.request().postDataJSON() as ReplaceSettingsRequest;
      writes.push(body);
      if (writes.length === 1) {
        stored = { ...stored, revision: stored.revision + 1 };
        return route.fulfill({ status: 409, json: { status: 409, detail: 'Revision changed' } });
      }
      expect(body.expected_revision).toBe(stored.revision);
      stored = { ...stored, revision: stored.revision + 1, settings: body.settings };
    }
    return route.fulfill({ json: stored });
  });
  await page.route('**/api/v1/admin/spend', (route) =>
    route.fulfill({ json: { metering_enabled: false, settings_revision: stored.revision } }),
  );

  await page.goto('/operations?tab=settings&section=service-configuration');
  await page.getByRole('button', { name: 'Edit Agent log retention' }).press('Enter');
  const retention = page.getByRole('spinbutton', { name: 'Agent log retention (days)' });
  await retention.fill('45');
  await page.getByRole('link', { name: 'Warm pools' }).click();
  await expect(page.getByRole('dialog', { name: 'Leave without saving?' })).toBeVisible();
  await page.getByRole('button', { name: 'Stay' }).click();
  await expect(page.getByRole('tab', { name: 'Platform settings' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  await expect(retention).toHaveValue('45');
  const save = page.getByRole('button', { name: 'Save settings' });
  await save.press('Enter');
  await expect(page.getByText('Your draft is retained.', { exact: false })).toBeVisible();
  await expect(retention).toHaveValue('45');
  await expect(save).toBeDisabled();
  expect(writes.map(({ expected_revision }) => expected_revision)).toEqual([originalRevision]);

  await page.getByRole('button', { name: 'Review retained draft' }).press('Enter');
  await expect(retention).toHaveValue('45');
  await save.press('Enter');
  await expect(page.getByText(`Settings saved at revision ${originalRevision + 2}.`)).toBeVisible();
  expect(writes.map(({ expected_revision }) => expected_revision)).toEqual([
    originalRevision,
    originalRevision + 1,
  ]);
  expect(writes.at(-1)?.settings.retention.agent_log_days).toBe(45);
  await page.getByRole('link', { name: 'Warm pools' }).click();
  await expect(page.getByRole('link', { name: 'Warm pools' })).toHaveAttribute(
    'aria-current',
    'page',
  );
});
