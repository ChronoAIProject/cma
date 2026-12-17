import { expect, test } from '@playwright/test';

for (const width of [390, 1600]) {
  for (const edge of ['bottom', 'right', 'corner'] as const) {
    for (const theme of ['light', 'dark']) {
      test(`Menu rows remain usable near the ${edge} at ${width}px in ${theme}`, async ({
        page,
      }) => {
        await page.setViewportSize({ width, height: 900 });
        await page.goto(`/e2e/migration/s2a-02.fixture.html?edge=${edge}&theme=${theme}`);
        await page.evaluate(
          () =>
            new Promise<void>((resolve) => {
              window.addEventListener('scrollend', () => resolve(), { once: true });
              window.scrollTo(0, 160);
            }),
        );
        const trigger = page.getByRole('button', { name: 'Open actions' });
        await page.keyboard.press('Tab');
        await expect(trigger).toBeFocused();
        await page.keyboard.press('Enter');
        const menu = page.getByRole('menu', { name: 'Actions' });
        const first = menu.getByRole('menuitem', { name: 'Alpha' });
        await expect(first).toBeFocused();
        await expect(first).toBeInViewport({ ratio: 1 });
        await page.setViewportSize({ width, height: 760 });
        await expect(first).toBeInViewport({ ratio: 1 });
        const bounds = await menu.boundingBox();
        expect(bounds).not.toBeNull();
        expect(bounds!.x).toBeGreaterThanOrEqual(0);
        expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(width);
        expect(bounds!.y + bounds!.height).toBeLessThanOrEqual(760);
        await page.keyboard.press('Escape');
        await expect(menu).toHaveCount(0);
        await expect(trigger).toBeFocused();
      });
    }
  }
}

test('Menu keeps the requested placement when there is room', async ({ page }) => {
  await page.goto('/e2e/migration/s2a-02.fixture.html');
  await page.getByRole('button', { name: 'Open actions' }).click();
  await expect(page.locator('.menu-popover')).toHaveAttribute('data-placement', 'bottom');
});

test('Menu dismisses on an outside click and preserves the clicked focus destination', async ({
  page,
}) => {
  await page.goto('/e2e/migration/s2a-02.fixture.html');
  const trigger = page.getByRole('button', { name: 'Open actions' });
  const menu = page.getByRole('menu', { name: 'Actions' });
  const popover = page.locator('.menu-popover');
  await trigger.press('Enter');
  await expect(menu.getByRole('menuitem', { name: 'Alpha' })).toBeFocused();
  const outside = page.getByRole('button', { name: 'Outside' });
  await outside.getByText('Outside').click();
  await expect(popover).toHaveCount(0);
  await expect(outside).toBeFocused();
  await trigger.press('Enter');
  await expect(menu.getByRole('menuitem', { name: 'Alpha' })).toBeFocused();
  await page.getByText('Page content').click();
  await expect(popover).toHaveCount(0);
  await expect(trigger).toBeFocused();
  await trigger.press('Enter');
  await expect(menu.getByRole('menuitem', { name: 'Alpha' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(popover).toHaveCount(0);
  await expect(trigger).toBeFocused();
  await expect(page.getByRole('status', { name: 'Selected action' })).toHaveText('alpha');
});

test('Menu typeahead reads plain and changing rich labels', async ({ page }) => {
  await page.clock.install();
  await page.goto('/e2e/migration/s2a-02.fixture.html');
  await page.getByRole('button', { name: 'Open actions' }).press('Enter');
  const menu = page.getByRole('menu', { name: 'Actions' });
  await expect(menu.getByRole('menuitem', { name: 'Alpha' })).toBeFocused();
  await page.keyboard.press('b');
  await expect(menu.getByRole('menuitem', { name: 'Beta' })).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await page.clock.fastForward(1000);
  await page.keyboard.press('z');
  const rich = menu.getByRole('menuitem', { name: 'Zebra workspace' });
  await expect(rich).toBeFocused();
  await rich.getByText('Zebra').hover();
  const updated = menu.getByRole('menuitem', { name: 'Yak workspace' });
  await expect(updated).toBeVisible();
  await page.keyboard.press('ArrowUp');
  await page.clock.fastForward(1000);
  await page.keyboard.press('y');
  await expect(updated).toBeFocused();
});
