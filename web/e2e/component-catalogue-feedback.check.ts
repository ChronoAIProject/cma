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

for (const width of [1600, 768, 390, 320]) {
  test(`"Start again" does not appear under the pointer at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.goto('/_dev/components#CommandFeedback');
    await page.evaluate(() => document.fonts.ready.then(() => undefined));
    const sample = page.locator('[data-state="No answer, so it may have happened"]');
    const check = sample.getByRole('button', { name: 'Check status: sample command' });
    await check.scrollIntoViewIfNeeded();
    const before = (await check.boundingBox())!;
    await check.click();

    const repeat = sample.getByRole('button', { name: 'Try again: sample command' });
    const restart = sample.getByRole('button', { name: 'Start again: sample command' });
    await expect(restart).toBeVisible();
    const [safe, quiet] = [(await repeat.boundingBox())!, (await restart.boundingBox())!];
    test.info().annotations.push({
      type: 'places',
      description: JSON.stringify({ width, before, safe, quiet }),
    });
    // A longer message can only move the row down.
    expect({ x: safe.x, width: safe.width }).toEqual({ x: before.x, width: before.width });
    expect(safe.y).toBeGreaterThanOrEqual(before.y);
    const isBeside = quiet.x >= before.x + before.width;
    const isBelow = quiet.y >= before.y + before.height;
    expect(isBeside || isBelow).toBe(true);

    // Somebody who keeps clicking at the old place gives nothing up.
    for (const share of [0.05, 0.5, 0.95])
      await page.mouse.click(before.x + before.width * share, before.y + before.height / 2);
    await expect(restart).toBeVisible();
    const overflow = await sample.evaluate((figure) => figure.scrollWidth - figure.clientWidth);
    expect(overflow).toBeLessThanOrEqual(0);
  });
}
