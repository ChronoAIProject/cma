import { expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { ADMIN_CAPABILITIES } from './operations-a11y-copy.fixture';
import { activityPageOne, activityPageTwo } from './operations-activity-sandbox-a11y.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';

function holdRead() {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { pending, release };
}

test(
  'Operations Activity keeps keyboard focus through a failed refresh and retry',
  async ({ page, baseURL }) => {
    const boundary = new LocalStartup();
    const metrics = new LocalUsageMetrics();
    await boundary.route(page, baseURL!);
    await metrics.route(page);
    await metrics.session(page, [...ADMIN_CAPABILITIES]);

    let reads = 0;
    const interrupted = holdRead();
    const retried = holdRead();
    await page.route('**/api/v1/admin/activity?**', async (route) => {
      const read = ++reads;
      if (read === 2) {
        await interrupted.pending;
        return route.abort();
      }
      if (read === 3) await retried.pending;
      return route.fulfill({
        json: { items: read === 1 ? activityPageOne : activityPageTwo, next: 'page-2' },
      });
    });
    await page.goto('/operations?tab=activity');
    const activity = page.getByRole('region', { name: 'Operator activity' });
    const initialRow = activity.getByRole('cell', { name: 'req-a11y-1' });
    await expect(initialRow).toBeVisible();
    const refresh = activity.getByRole('button', { name: 'Refresh records' });
    const pending = activity.getByRole('button', { name: 'Refreshing records…' });
    const alert = activity.getByRole('alert');

    await activity.getByRole('button', { name: 'Apply filters' }).focus();
    await page.keyboard.press('Tab');
    await expect(refresh).toBeFocused();
    const bounds = () =>
      activity.getByRole('button', { name: /^Refresh(ing)? records/ }).evaluate((button) => {
        const { x, y, width, height } = button.getBoundingClientRect();
        return [x, y, width, height];
      });
    const anchor = await bounds();
    const expectStableRefresh = async () => {
      const current = await bounds();
      for (const [index, value] of current.entries()) {
        expect(Math.abs(value - anchor[index]!)).toBeLessThanOrEqual(1);
      }
    };
    await page.keyboard.press('Enter');
    const tableStatus = activity
      .getByRole('region', { name: 'Activity', exact: true })
      .getByRole('status');
    await expect(tableStatus).toBeVisible();
    await expect(tableStatus).toHaveText('Refreshing records');
    await expect(initialRow).toBeVisible();
    await expect(pending).toBeFocused();
    await expect(pending).toBeInViewport();
    await expect(pending).toBeDisabled();
    await expect(pending).toHaveAttribute('aria-busy', 'true');
    await expectStableRefresh();
    await page.keyboard.press('Enter');
    await page.keyboard.press('Space');
    interrupted.release();

    await expect(alert).toContainText(
      'Could not load Activity records. Use Refresh records to try again.',
    );
    await expect(initialRow).toHaveCount(0);
    await expect(refresh).toBeFocused();
    await expect(refresh).toBeInViewport();
    await expect(refresh).toBeEnabled();
    await expect(refresh).not.toHaveAttribute('aria-busy', 'true');
    await expectStableRefresh();

    await page.keyboard.press('Enter');
    await expect(pending).toBeDisabled();
    await expect(pending).toBeFocused();
    retried.release();
    await expect(activity.getByRole('cell', { name: 'req-a11y-3' })).toBeVisible();
    await expect(alert).toHaveCount(0);
    await expect(refresh).toBeFocused();
    await expect(refresh).toBeInViewport();
    await expectStableRefresh();
    await page.keyboard.press('Tab');
    await expect(activity.getByRole('button', { name: 'Next page' })).toBeFocused();
    expect(reads).toBe(3);
    expect(boundary.errors).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.writes).toEqual([]);
  },
  ['reduce', 'no-preference'],
);
