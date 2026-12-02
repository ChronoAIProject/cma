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
    const dialog = page.getByRole('dialog', { name: 'Channel settings', exact: true });
    await expect(dialog.getByLabel('Channel name', { exact: true })).toHaveValue('Team workspace');
    await capture('gateway-channel-settings');
  });

  test('Activity delivery', async ({ page, capture, viewport }) => {
    await page
      .getByRole('region', { name: 'Delivery map' })
      .getByRole('button', { name: 'Activity', exact: true })
      .click();
    const dialog = page.getByRole('dialog');
    await expect(dialog.getByText('event-fixture', { exact: true })).toBeVisible();
    const outcome = dialog.getByText('Delivery confirmed', { exact: true });
    if (viewport!.width === 1600) await outcome.scrollIntoViewIfNeeded();
    await expect(outcome).toBeInViewport({ ratio: 1 });
    await capture('gateway-activity');
  });
});
