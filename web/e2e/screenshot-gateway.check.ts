import { expect } from '@playwright/test';
import { test } from './screenshot-regression.fixture';

test.describe('Event Gateway', () => {
  test.beforeEach(async ({ page, appearance, viewport }) => {
    await page.goto('/event-gateway');
    await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
      appearance === 'dark' ? 1 : 0,
    );
    if (viewport!.width === 390) {
      await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
    }
    const channels = page.getByRole('region', { name: 'Channels', exact: true });
    await channels.getByRole('treeitem', { name: /^Team workspace/ }).click();
    await expect(page.getByRole('region', { name: 'Delivery map' })).toBeVisible();
    await expect(page.getByRole('button', { name: /^Channel: Team workspace/ })).toBeVisible();
  });

  test('selected channel', async ({ capture }) => {
    await capture('gateway-channel');
  });

  test('channel settings', async ({ page, capture }) => {
    await page.getByRole('button', { name: /^Channel: Team workspace/ }).press('Enter');
    const inspector = page.getByRole('complementary', { name: 'Channel settings', exact: true });
    await expect(inspector.getByLabel('Channel name', { exact: true })).toHaveValue(
      'Team workspace',
    );
    await capture('gateway-channel-settings');
  });

  test('Activity delivery', async ({ page, capture }) => {
    await page
      .getByRole('region', { name: 'Delivery map' })
      .getByRole('button', { name: 'Activity', exact: true })
      .click();
    const activity = page
      .getByRole('complementary', { name: 'Channel settings', exact: true })
      .getByRole('region', { name: 'Activity', exact: true });
    await expect(activity.getByText('event-fixture', { exact: true })).toBeVisible();
    const receipt = activity
      .getByRole('list', { name: 'Delivery receipts for Nyxbot reviewer' })
      .getByText('Delivery confirmed', { exact: true });
    await receipt.scrollIntoViewIfNeeded();
    await expect(receipt).toBeInViewport({ ratio: 1 });
    await capture('gateway-activity');
  });
});
