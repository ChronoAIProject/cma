import { expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { ADMIN_CAPABILITIES } from './operations-a11y-copy.fixture';
import { activityPageOne, activityPageTwo } from './operations-activity-sandbox-a11y.fixture';
import { test } from './screenshot-regression.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';

for (const state of ['pending', 'failed'] as const) {
  test(`Operations Activity refresh ${state}`, async ({ page, baseURL, capture }) => {
    const metrics = new LocalUsageMetrics();
    await new LocalStartup().route(page, baseURL!);
    await metrics.route(page);
    await metrics.session(page, [...ADMIN_CAPABILITIES]);
    let release!: () => void;
    const interrupted = new Promise<void>((resolve) => {
      release = resolve;
    });
    let reads = 0;
    await page.route('**/api/v1/admin/activity?**', async (route) => {
      const read = ++reads;
      if (read === 2) {
        await interrupted;
        return route.abort();
      }
      return route.fulfill({
        json: { items: read === 1 ? activityPageOne : activityPageTwo, next: 'page-2' },
      });
    });
    try {
      await page.goto('/operations?tab=activity');
      const activity = page.getByRole('region', { name: 'Operator activity' });
      const initialRow = activity.getByRole('cell', { name: 'req-a11y-1' });
      await expect(initialRow).toBeVisible();
      const refresh = activity.getByRole('button', { name: 'Refresh records' });
      await activity.getByRole('button', { name: 'Apply filters' }).focus();
      await page.keyboard.press('Tab');
      await expect(refresh).toBeFocused();
      const focusRing = await refresh.evaluate((button) => getComputedStyle(button).boxShadow);
      await page.keyboard.press('Enter');
      if (state === 'pending') {
        const pending = activity.getByRole('button', { name: 'Refreshing records…', exact: true });
        const status = activity
          .getByRole('region', { name: 'Activity', exact: true })
          .getByRole('status');
        await expect(status).toHaveText('Refreshing records');
        await expect(initialRow).toBeVisible();
        await expect(pending).toHaveText('Refreshing records…');
        await expect(pending).toBeInViewport();
        await expect(pending).toBeFocused();
        await expect(pending).toBeDisabled();
        expect(focusRing).not.toBe('none');
        await expect(pending).toHaveCSS('box-shadow', focusRing);
        await expect(pending).toHaveCSS('opacity', '1');
        await capture('operations-activity-refresh-pending');
      } else {
        release();
        const alert = activity.getByRole('alert');
        await expect(alert).toContainText('Could not load Activity records');
        await expect(refresh).toBeFocused();
        await capture('operations-activity-refresh-failed');
        await page.keyboard.press('Enter');
        await expect(activity.getByRole('cell', { name: 'req-a11y-3' })).toBeVisible();
        await expect(alert).toHaveCount(0);
      }
    } finally {
      release();
    }
  });
}
