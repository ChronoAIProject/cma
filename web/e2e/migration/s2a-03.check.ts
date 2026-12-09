import { expect, test } from '@playwright/test';

for (const width of [390, 1440]) {
  test(`Popover stays in bounds and dismisses before its parent at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 800 });
    await page.goto('/e2e/migration/s2a-03.fixture.html');
    await page.getByRole('button', { name: 'Open dialog' }).click();
    const modal = page.getByRole('dialog', { name: 'Settings' });
    const trigger = modal.getByRole('button', { name: 'Open card' });
    const card = page.getByRole('dialog', { name: 'Controls' });
    await trigger.click();
    await expect(card.getByRole('button', { name: 'First control' })).toBeFocused();
    await expect(modal.getByRole('dialog', { name: 'Controls' })).toHaveCount(0);
    const bounds = await card.boundingBox();
    expect(bounds).not.toBeNull();
    if (bounds === null) throw new Error('Expected a rendered Popover');
    expect(bounds.x).toBeGreaterThanOrEqual(12);
    expect(bounds.x + bounds.width).toBeLessThanOrEqual(width - 12);

    const menuTrigger = card.getByRole('button', { name: 'Open menu' });
    await menuTrigger.click();
    const option = page.getByRole('menuitem', { name: 'First option' });
    await expect(option).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(option).toHaveCount(0);
    await expect(menuTrigger).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(card).toHaveCount(0);
    await expect(trigger).toBeFocused();

    await trigger.click();
    const outside = modal.getByRole('button', { name: 'Outside card' });
    await outside.click();
    await expect(card).toHaveCount(0);
    await expect(outside).toBeFocused();
    await expect(modal).toBeVisible();
  });
}
