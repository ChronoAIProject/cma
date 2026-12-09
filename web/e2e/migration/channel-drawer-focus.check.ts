import { expect, test } from '@playwright/test';
import { setup } from '../channel-setup.fixture';

for (const theme of ['light', 'dark'] as const) {
  test(`Mobile New channel hands off drawer focus in ${theme}`, async ({ page, baseURL }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
    await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
    await setup(page, baseURL!);
    await page.getByRole('button', { name: 'Cancel', exact: true }).press('Enter');
    const opener = page.getByRole('button', { name: 'Show navigation', exact: true });
    const drawer = page.getByRole('dialog', { name: 'Navigation', exact: true });
    await opener.press('Enter');
    await expect(drawer).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(drawer).toBeHidden();
    await expect(opener).toBeFocused();
    await opener.press('Enter');
    await drawer.getByRole('button', { name: 'New channel', exact: true }).press('Enter');
    await expect(drawer).toBeHidden();
    await expect(page.getByRole('heading', { name: 'New channel', exact: true })).toBeFocused();
    await page.getByRole('button', { name: 'Cancel', exact: true }).press('Enter');
    await expect(
      page
        .getByRole('region', { name: 'Channel workspace' })
        .getByRole('button', { name: 'New channel', exact: true }),
    ).toBeFocused();
  });
}
