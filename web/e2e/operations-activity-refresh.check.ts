import { expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { ADMIN_CAPABILITIES } from './operations-a11y-copy.fixture';
import { activityPageOne, activityPageTwo } from './operations-activity-sandbox-a11y.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';

const activityRoute = '**/api/v1/admin/activity?**';
const refreshError = 'Could not load Activity records. Use Refresh records to try again.';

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
    await page.route(activityRoute, async (route) => {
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
    await page.keyboard.press('Enter');
    await page.keyboard.press('Space');
    interrupted.release();

    await expect(alert).toContainText(refreshError);
    await expect(initialRow).toHaveCount(0);
    await expect(refresh).toBeFocused();
    await expect(refresh).toBeInViewport();
    await expect(refresh).toBeEnabled();
    await expect(refresh).not.toHaveAttribute('aria-busy', 'true');

    await page.keyboard.press('Enter');
    await expect(pending).toBeDisabled();
    await expect(pending).toBeFocused();
    retried.release();
    await expect(activity.getByRole('cell', { name: 'req-a11y-3' })).toBeVisible();
    await expect(alert).toHaveCount(0);
    await expect(refresh).toBeFocused();
    await expect(refresh).toBeInViewport();
    await page.keyboard.press('Tab');
    await expect(activity.getByRole('button', { name: 'Next page' })).toBeFocused();
    expect(reads).toBe(3);
    expect(boundary.errors).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.writes).toEqual([]);
  },
  ['reduce', 'no-preference'],
);

test('Operations Activity announces an offline refresh failure and recovers on retry', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, [...ADMIN_CAPABILITIES]);

  const context = page.context();
  let offline = false;
  let reads = 0;
  await page.route('**/auth/session', (route) => (offline ? route.continue() : route.fallback()));
  await page.route(activityRoute, (route) => {
    const read = ++reads;
    if (offline) return route.continue();
    return route.fulfill({
      json: { items: read === 1 ? activityPageOne : activityPageTwo, next: 'page-2' },
    });
  });

  await page.goto('/operations?tab=activity');
  const activity = page.getByRole('region', { name: 'Operator activity' });
  await expect(activity.getByRole('cell', { name: 'req-a11y-1' })).toBeVisible();
  const refresh = activity.getByRole('button', { name: 'Refresh records' });
  const alert = activity.getByRole('alert').filter({ hasText: refreshError });
  const instructions = alert.getByText(refreshError, { exact: true });

  await activity.getByRole('button', { name: 'Apply filters' }).focus();
  await page.keyboard.press('Tab');
  await expect(refresh).toBeFocused();
  // Exercise a reader who can see the focused control at the bottom of the scroll panel.
  await refresh.evaluate((button) => {
    const panel = button.closest('[role="tabpanel"]');
    if (!panel) throw new Error('Expected the Activity tab panel');
    const roomBelow = panel.getBoundingClientRect().bottom - button.getBoundingClientRect().bottom;
    panel.scrollTop -= Math.max(0, roomBelow - 8);
  });
  await expect(refresh).toBeInViewport({ ratio: 1 });
  offline = true;
  await context.setOffline(true);
  const failedSession = page.waitForEvent('requestfailed', {
    predicate: (request) => new URL(request.url()).pathname === '/auth/session',
  });
  const failedRead = page.waitForEvent('requestfailed', {
    predicate: (request) => new URL(request.url()).pathname === '/api/v1/admin/activity',
  });
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await page.keyboard.press('Enter');
  await Promise.all([failedSession, failedRead]);
  await expect(alert).toBeVisible();
  await expect(instructions).toBeInViewport({ ratio: 1 });
  await expect(refresh).toBeFocused();
  await expect(refresh).toBeInViewport({ ratio: 1 });
  await expect(refresh).toBeEnabled();

  offline = false;
  const restoredSession = page.waitForResponse(
    (response) => new URL(response.url()).pathname === '/auth/session' && response.ok(),
  );
  await context.setOffline(false);
  await restoredSession;
  await expect(instructions).toBeInViewport({ ratio: 1 });
  await page.keyboard.press('Enter');
  await expect(activity.getByRole('cell', { name: 'req-a11y-3' })).toBeVisible();
  await expect(alert).toHaveCount(0);
  await expect(refresh).toBeFocused();
  await expect(refresh).toBeInViewport({ ratio: 1 });
  await page.keyboard.press('Tab');
  await expect(activity.getByRole('button', { name: 'Next page' })).toBeFocused();
  expect(reads).toBe(3);
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});
