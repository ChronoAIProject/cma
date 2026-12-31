import { expect, test } from '@playwright/test';

const fixture = '/e2e/migration/tabs-tooltip-followup.fixture.html';

test.describe('context disclosure on touch', () => {
  test.use({ hasTouch: true, viewport: { width: 390, height: 900 } });

  test('flips at the top edge and leaves the trigger tappable', async ({ page }) => {
    await page.goto(fixture);
    const trigger = page.getByRole('button', { name: /^Context usage:/ });
    await trigger.tap();

    const tooltip = page.getByRole('dialog', { name: 'Composer usage' });
    await expect(tooltip.locator('..')).toHaveAttribute('data-placement', 'bottom');
    await expect(tooltip).toBeInViewport({ ratio: 1 });
    const target = await trigger.boundingBox();
    expect(target).toBeTruthy();
    await page.touchscreen.tap(target!.x + target!.width / 2, target!.y + target!.height / 2);
    await expect(tooltip).toHaveCount(0);
  });
});

for (const width of [390, 1600]) {
  test('quick-message disclosure fits its content at ' + width + 'px', async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto(fixture);
    const trigger = page.getByRole('button', { name: 'Summarize plan' });
    await trigger.hover();

    const tooltip = page.getByRole('tooltip');
    await expect(tooltip).toHaveText('Summarize the current plan.');
    await expect(tooltip).toBeInViewport({ ratio: 1 });
    expect((await tooltip.boundingBox())!.height).toBeLessThan(64);

    await tooltip.hover();
    await expect(tooltip).toBeVisible();
    await page.mouse.move(width - 10, 880);
    await expect(tooltip).toHaveCount(0);
  });
}
