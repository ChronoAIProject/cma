import { expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { ADMIN_CAPABILITIES } from './operations-a11y-copy.fixture';
import { activityPageOne, activityPageTwo } from './operations-activity-sandbox-a11y.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';

const recorded = '2026-11-30T10:01:00.123Z';

test('LOCAL Activity preserves recorded-time order and filter focus', async ({ page, baseURL }) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);

  const first = { ...activityPageOne[1]!, recorded_at: recorded };
  const second = { ...activityPageOne[0]!, recorded_at: recorded };
  const legacy = { ...activityPageTwo[0]!, channel: 'web' };
  await page.route('**/api/v1/admin/activity?**', (route) => {
    const cursor = new URL(route.request().url()).searchParams.get('cursor');
    return route.fulfill({
      json: cursor
        ? { items: [second, legacy], next: null }
        : { items: [first], next: 'same-recorded-time' },
    });
  });

  await page.goto('/operations?tab=activity');
  const activity = page.getByRole('region', { name: 'Operator activity' });
  const table = activity.getByRole('table', { name: 'Activity' });
  await expect(table.getByRole('columnheader', { name: 'Recorded time (SGT)' })).toBeVisible();

  const firstRow = table.getByRole('row').filter({ hasText: first.request_id! });
  await expect(firstRow.locator('time').first()).toHaveAttribute('datetime', recorded);
  const eventTime = firstRow.locator('summary').filter({ hasText: 'Event time (SGT)' });
  await expect(firstRow.getByTitle(first.at)).toBeHidden();
  await eventTime.press('Enter');
  await expect(eventTime).toBeFocused();
  await expect(firstRow.getByTitle(first.at)).toBeVisible();

  for (const [label, value] of [
    ['Entry channel', 'Web'],
    ['Request result', 'Succeeded'],
  ] as const) {
    const trigger = activity.getByRole('button', { name: label, exact: true });
    await expect(activity.locator('form').getByText(label, { exact: true })).toBeVisible();
    await trigger.press('Enter');
    await page.getByRole('menuitemradio', { name: value, exact: true }).press('Enter');
    await expect(trigger).toBeFocused();
  }
  const apply = activity.getByRole('button', { name: 'Apply filters' });
  const filtered = page.waitForResponse((response) => {
    const query = new URL(response.url()).searchParams;
    return response.ok() && query.get('channel') === 'web' && query.get('result') === 'succeeded';
  });
  await apply.press('Enter');
  await filtered;
  await expect(firstRow).toBeVisible();
  await expect(apply).toBeFocused();

  const next = activity.getByRole('button', { name: 'Next page' });
  const continued = page.waitForResponse((response) => {
    const query = new URL(response.url()).searchParams;
    return (
      response.ok() &&
      query.get('cursor') === 'same-recorded-time' &&
      query.get('channel') === 'web' &&
      query.get('result') === 'succeeded'
    );
  });
  await next.press('Enter');
  await continued;
  await expect(next).toBeFocused();
  await expect(firstRow).toHaveCount(0);
  const secondRow = table.getByRole('row').filter({ hasText: second.request_id! });
  await expect(secondRow.locator('time').first()).toHaveAttribute('datetime', recorded);
  const legacyRow = table.getByRole('row').filter({ hasText: legacy.request_id! });
  await expect(legacyRow.getByText('Event time (SGT)', { exact: true })).toBeVisible();
  await expect(legacyRow.locator('time')).toHaveAttribute('datetime', legacy.at);
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});
