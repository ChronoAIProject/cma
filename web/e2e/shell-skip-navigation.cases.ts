import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport, routePolicy } from './shell-layout.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL skip navigation at ${width}px in ${theme}`, async ({ page, baseURL }, info) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await routePolicy(page);
      await page.route('**/api/v1/documents?**', (route) =>
        route.fulfill({ json: { items: [], next: null } }),
      );
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.goto('/');

      const main = page.getByRole('main');
      const skip = page.getByRole('link', { name: 'Skip to main content' });
      const navigation = page.getByRole('button', { name: 'Show navigation', exact: true });
      const brand = page.getByRole('link', { name: 'CMA home', exact: true });
      const phone = width === 390;
      const skipToMain = async (surface: string) => {
        await expect(page.locator(':focus')).toHaveAccessibleName('Skip to main content');
        await expect(skip).toBeFocused();
        await insideViewport(skip);
        expect((await skip.boundingBox())!.width).toBeGreaterThan(1);
        await skip.click({ trial: true });
        await page.screenshot({ path: info.outputPath(`${surface}-${width}-${theme}.png`) });
        const url = page.url();
        await page.keyboard.press('Enter');
        await expect(main).toBeFocused();
        await expect(page).toHaveURL(url);
        await page.keyboard.press('Tab');
        await expect(main.locator(':focus')).toBeVisible();
      };

      await expect(main.getByLabel('Your task')).toBeVisible();
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await page.keyboard.press('Tab');
      await skipToMain('home');

      if (phone) {
        await navigation.click();
        await expect(page.locator('.frame__center')).toHaveAttribute('inert', '');
        await expect(brand).toBeFocused();
        await page.keyboard.press('Shift+Tab');
        await skipToMain('drawer');
        await expect(navigation).toHaveAttribute('aria-expanded', 'false');
        await navigation.click();
      }

      await page.getByRole('link', { name: 'Artifacts', exact: true }).click();
      await expect(main.getByRole('heading', { name: 'Artifacts', exact: true })).toBeVisible();
      await (phone ? navigation : brand).focus();
      await page.keyboard.press('Shift+Tab');
      await skipToMain('artifacts');
      await expect(main.getByRole('link', { name: 'Help finding your outputs' })).toBeFocused();
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
