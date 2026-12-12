import { expect, test } from '@playwright/test';

test('AsyncStatus announces the sample only after the demo action', async ({ page }) => {
  await page.clock.install();
  await page.goto('/_dev/components#AsyncStatus');
  const sample = page.locator('#AsyncStatus');
  await expect(sample.getByRole('heading', { name: 'AsyncStatus', exact: true })).toBeVisible();
  await page.clock.runFor(100);
  const announcement = page
    .locator('[aria-live="polite"]')
    .getByText('No sample items', { exact: true });
  await expect(announcement).toHaveCount(0);

  const show = sample.getByRole('button', { name: 'Announce sample empty state' });
  await show.press('Enter');
  await page.clock.runFor(100);
  await expect(sample.getByText('No sample items', { exact: true })).toBeVisible();
  await expect(announcement).toHaveCount(1);
  await expect(show).toBeFocused();
});

test('the catalogue publishes and dismisses a sample notification', async ({ page }) => {
  await page.goto('/_dev/components');
  const example = page.locator('#ToastRegion');
  const trigger = example.getByRole('button', { name: 'Show sample notification' });
  const notifications = example.getByRole('region', { name: 'Notifications' });
  await trigger.click();
  await expect(notifications.getByRole('listitem')).toContainText('Sample saved.');
  await notifications.getByRole('button', { name: 'Dismiss notification' }).click();
  await expect(notifications.getByRole('listitem')).toHaveCount(0);
});
